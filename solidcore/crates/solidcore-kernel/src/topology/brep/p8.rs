//! `SmBrep`, part 8: making faces from surfaces and from loops of curves.
//!
//! Upstream: `source/SMLib/src/SmBrep.cpp`, `source/SMLib/inc/SmBrep.h`.
//!
//! | Rust                                   | Upstream                                  |
//! |----------------------------------------|-------------------------------------------|
//! | [`create_faces_with_curves`]           | `SmBrep::CreateFacesWithCurves`           |
//! | [`create_planar_faces_with_3d_curves`], [`create_planar_faces_with_3d_curves_and_edges`] | `SmBrep::CreatePlanarFacesWith3DCurves` |
//! | [`create_planar_face_with_3d_curves`]  | `SmBrep::CreatePlanarFaceWith3DCurves`    |
//! | [`create_face_in_region_from_surface`] | `SmBrep::CreateFaceInRegionFromSurface`   |
//! | [`create_face_from_surface`]           | `SmBrep::CreateFaceFromSurface`           |
//! | [`create_faces_from_surface`]          | `SmBrep::CreateFacesFromSurface`          |
//! | [`make_faces_with_curves`]             | `SmBrep::MakeFacesWithCurves`             |
//! | [`FaceBuildEnv`]                       | (the notification and mark state the Euler operators take) |
//! | [`NewFaces`], [`FaceInRegion`]         | (the out-parameters)                      |
//!
//! Deviations:
//! - **Object model.** Free functions over a [`Brep`]; pointer arguments are `Option`s
//!   (a `None` region is the infinite region, as upstream's `NULL`), out-parameters are
//!   return values and are only returned on success. Curves and surfaces are values the
//!   functions consume (upstream: "consumed"). Where upstream shares one surface between
//!   several faces (`CreatePlanarFaceWith3DCurves` with several outer loops), each face
//!   gets a copy. `SmTemporaryChangeValue<m_bEditingEnabled>` sets the flag and restores
//!   it on every return.
//! - **Notifications.** The Euler operators notify through the caller's [`NotifyEnv`];
//!   the new face's surface owner is named by the caller's `this_face`, as in
//!   [`p7::make_face_with_curves`].
//! - **Exact natural trims (WR-722).** Faces made on a surface's parameter rectangle
//!   keep its given iso-line pcurves as their trims where the sides' 3D curves are the
//!   surface's own iso curves ([`natural_sides_are_exact`]) and lift onto it
//!   ([`natural_sides_lift`]); upstream drops them and projects
//!   each edge's curve again, a fit. Reprojecting a closed section at a collapsed horn
//!   rail can choose a different singular parameter. The trims lie on the net their curves
//!   are read off, so no edge is raised here, on a definition's net either; the stitch
//!   covers the edges it joins ([`crate::topology::edgeuse::p3::cover_joined_trims`]).
//! - **Pole partitions.** After continuity splitting, a B-spline patch is also split
//!   at interior knot iso curves whose positive-weight control points coincide within
//!   the B-rep tolerance. A horn sweep's collapsed rail then lies on face boundaries,
//!   independently of the closed profile's seam. A patch whose isos collapse at every
//!   knot in a direction is thinner than the tolerance there and is not split.
//! - **Dead code.** `CreateFaceInRegionFromSurface`'s "new algorithm" branch is not
//!   ported: `sbUseOldAlgorithm` is a `static constexpr TRUE`, so it is unreachable.
//! - **Null dereferences** upstream are [`SolidError::InvalidInput`]: a null surface
//!   for `CreateFacesWithCurves` (`GetNaturalUVDomain` before the check in
//!   `CreateFaceInRegionFromSurface`), a null 3D curve or a null UV curve in a split
//!   `MakeFacesWithCurves` (read through `SmCurveLoops`), curve or orientation counts
//!   shorter than the loop counts (read past the arrays), a failed
//!   `CreateIsoParametricCurve` (a null iso curve is intersected), a failed
//!   `CreateBySplitCurve` (a null curve goes into the loops), a first
//!   `EvaluatePoint` failure in the loop/patch association (an uninitialised point is
//!   dropped), and a `MakeFaceWithCurves` that succeeds without a face (its
//!   `m_bRectangularTrim` is set). A plane fit that fails with
//!   [`SolidError::InvalidInput`] (an input `CreatePlaneWith3DCurves` mishandles
//!   upstream, e.g. the zero-area loop of `FindOuterLoops`, UB-119) returns that error,
//!   not `SM_ERR`.
//! - **Upstream bug kept.** In `MakeFacesWithCurves` the curves of each outer loop group
//!   are counted with `sThisPatchLoops.m_sLoopCounts[ll]` (the patch's loops from the
//!   first) but read from the group's own curve list: for a patch's second group the
//!   counts are those of the first group (WR-210). Reads past
//!   the group's curves are [`SolidError::InvalidInput`].
//! - **Ignored statuses** stay ignored (`EditParameterization` of the UV trim curves,
//!   `SetTolerance`, `GlobalCurveIntersect`, `InsertIntoLoops`, `UpdateSolutionObjects`,
//!   `AppendLoop`, `FindOuterLoops`, `Copy`, `DeleteEdge`/`DeleteVertex` after
//!   `DeleteFace`, the per-patch `MakeFaceWithCurves`); [`SolidError::Unported`] always
//!   propagates. A failed `FindOuterLoops` leaves no outer loop group (its i/o lists as
//!   the port left them).
//! - **Tolerances.** The loop and iso curves of `MakeFacesWithCurves` belong to no edge,
//!   so `SmTol::GetXSectTol3d(iso, loop)` is twice the system zone tolerance and
//!   `SmTol::GetZoneTol3d(context)` the context's.
//! - **Unported callees** return [`SolidError::Unported`]: `DeleteEdge` / `DeleteVertex`
//!   (`topology.brep_p4`). `DeleteFace` (`topology.brep_p3`), `MakeVertexLoop`
//!   (`topology.brep_p9`), `MakeEdgeInFace` (`topology.brep_p5`), `MakeFaceWithCurves`
//!   (`topology.brep_p7`) and `sm_MarkLoopsToDelete` (`topology.brep_p1`) call their
//!   ports, which may defer further.
//! - **Bounds.** No recursion here (`sm_MarkLoopsToDelete` bounds its own); every loop
//!   runs over input arrays, B-rep lists or the solutions of a finite intersection, whose
//!   splits are bounded by the solutions found.

use crate::curve::crv_on_surf::CrvOnSurf;
use crate::curve::curve::p8::CurveIntersectOptions;
use crate::curve::curve::Curve;
use crate::curve::line::Line;
use crate::error::topology::TopologyFailure;
use crate::error::{
    ignore_status, ignored, EntityRef, ErrorKind, Failure, Result, SolidError, SM_ERR_NULL_POINTER,
};
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::geom_utility::p2::ContinuityType;
use crate::geom::global_solver::SolverOperation;
use crate::geom::object::ObjectRef;
use crate::geom::point_set::{PointContainment, PointSequence};
use crate::geom::solution_array::{SolutionArray, SolutionType, SortKey};
use crate::geom::tol::{self, SmallTopoType};
use crate::intersect::point_class::{PointClassType, PointClassification};
use crate::kernel::Kernel;
use crate::math::{Point2, Point3, Vec2, Vec3, EFF_ZERO, EFF_ZERO_SQRT};
use crate::nurbs::b_spline_surface::p1::SurfParamType;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::nurbs::knots::Side;
use crate::primitive::primitive_creation::p2::net_on_a_line;
use crate::query::face::p1 as qf1;
use crate::query::face::p2 as qf2;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::brep::p3::{self, DeleteFaceOptions};
use crate::topology::brep::p5::{self, EdgeInFace};
use crate::topology::brep::p7::{self, FaceCurvesInput};
use crate::topology::brep::{p1, p9};
use crate::topology::edge::NotifyEnv;
use crate::topology::face::p2 as face2;
use crate::topology::loopuse;
use crate::topology::topology_traverser::Marks;
use crate::topology::trimming_tools::curve_loops::{
    CurveIntersections, CurveKey, CurveLoops, IsoXSectSegment, LoopObject, StoreDomains,
};
use crate::topology::trimming_tools::{find_outer_loops, loop_polygon};
use crate::topology::vertex;
use crate::topology::{Brep, EdgeId, FaceId, LoopId, RegionId, ShellId, VertexId};

const OP: &str = "topology::brep::p8";

/// The state the Euler operators of the face builders take: the caller's notification
/// environment, the topology marks of [`p3::delete_face`] and the identity the new
/// faces' surfaces are owned under (see [`p7::make_face_with_curves`]).
pub struct FaceBuildEnv<'a, 'e> {
    /// The notification environment.
    pub env: &'a mut NotifyEnv<'e>,
    /// The topology marks.
    pub marks: &'a mut Marks,
    /// The identity of a new face (`this` of `SmFace`, the owner of its surface).
    pub this_face: &'a dyn Fn(FaceId) -> ObjectRef,
}

/// A face made by [`create_face_in_region_from_surface`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FaceInRegion {
    /// `rpNewShell`: the new shell [`p7::make_face_with_curves`] reports, if any.
    pub shell: Option<ShellId>,
    /// `rpNewFace`.
    pub face: FaceId,
}

/// The faces made by [`create_faces_with_curves`] and [`make_faces_with_curves`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct NewFaces {
    /// `rpNewRegion` (`MakeFacesWithCurves` only): the region split off, if any.
    pub region: Option<RegionId>,
    /// `rpNewShell`: the new shell, if any.
    pub shell: Option<ShellId>,
    /// `rResultingFaces` / `rNewFaces`.
    pub faces: Vec<FaceId>,
    /// (not upstream; [`create_faces_with_curves`] only) The edge made from each curve,
    /// in the order of the curves given.
    pub curve_edges: Vec<Option<EdgeId>>,
}

fn invalid(reason: &'static str) -> SolidError {
    SolidError::invalid_input(OP, reason)
}

/// `v[i]`, which upstream reads unchecked.
fn at<T>(v: &[T], i: usize) -> Result<&T> {
    v.get(i)
        .ok_or_else(|| invalid("index past the input arrays"))
}

/// `SmTemporaryChangeValue<SmBoolean>(m_bEditingEnabled, TRUE)` around `f`.
fn with_editing<R>(b: &mut Brep, f: impl FnOnce(&mut Brep) -> Result<R>) -> Result<R> {
    let saved = b.editing_enabled();
    b.set_editing_enabled(true);
    let r = f(b);
    b.set_editing_enabled(saved);
    r
}

/// `SER(SM_ERR)` after a failed call: the cause `cause` builds from the class of the call's
/// error, with that error as its cause and status `SM_ERR`, so the failure takes its class
/// from the error it caught; [`SolidError::Unported`] goes through.
fn caused(cause: fn(ErrorKind) -> TopologyFailure) -> impl Fn(SolidError) -> SolidError {
    move |e| {
        if e.is_unported_or_cancelled() {
            e
        } else {
            Failure::new(OP, cause(e.kind())).caused_by(e).into_error()
        }
    }
}

/// A topology failure of p8 ([`SolidError::topology`]).
fn failure(cause: TopologyFailure) -> SolidError {
    SolidError::topology(OP, cause)
}

/// A defect ([`TopologyFailure::Defect`]) with the status `status` of the site it replaces.
fn defect(why: &'static str, status: i32) -> SolidError {
    Failure::new(OP, TopologyFailure::Defect { why })
        .with_status(status)
        .into_error()
}

/// `if(SM_SUCCESS != CreatePlaneWith3DCurves(..)) return SM_ERR`: `SM_ERR`, except that
/// [`SolidError::Unported`] and [`SolidError::InvalidInput`] (the port's marker of an
/// input upstream mishandles, e.g. `FindOuterLoops`' zero-area loop, UB-119) go through.
fn plane_failed(e: SolidError) -> SolidError {
    match e {
        SolidError::InvalidInput { .. } | SolidError::PortInvariant { .. } => e,
        other => caused(|class| TopologyFailure::NoPlaneThroughCurves { class })(other),
    }
}

// ---- B-rep editing callees -------------------------------------------------------------

/// `DeleteEdge(edge)` (default `pOptSurfaceToKeep = NULL`; unit `topology.brep_p4`).
fn delete_edge(k: &mut Kernel, b: &mut Brep, env: &mut NotifyEnv<'_>, e: EdgeId) -> Result<()> {
    super::p4::delete_edge(k, b, &mut super::p4::DeleteEnv::from_notify(env), e, None)
}

/// `DeleteVertex(vertex)` (unit `topology.brep_p4`).
fn delete_vertex(k: &mut Kernel, b: &mut Brep, env: &mut NotifyEnv<'_>, v: VertexId) -> Result<()> {
    super::p4::delete_vertex(k, b, &mut super::p4::DeleteEnv::from_notify(env), v)
}

// ---- CreateFaceInRegionFromSurface ----------------------------------------------------

/// `CreateFaceInRegionFromSurface`: makes a face in `region` (the infinite region for
/// `None`) on `surface` trimmed to `uv_domain` (a sub-domain of the surface's natural
/// domain), bounded by edges on the domain's natural trim curves
/// ([`Surface::create_natural_uv_trim_curves`], counter-clockwise from the `U` minimum
/// side, degenerate curves kept) through [`p7::make_face_with_curves`], and marks the
/// face's trim rectangular. Face containment in the region is not tested.
///
/// # Errors
///
/// `SM_ERR_NULL_POINTER` without surface; `SM_ERR` when `uv_domain` is not contained
/// in the natural domain (within `SM_EFF_ZERO`) or `MakeFaceWithCurves` fails; those of
/// `CreateNaturalUVTrimCurves`; [`SolidError::Unported`] (see the module docs).
pub fn create_face_in_region_from_surface(
    k: &mut Kernel,
    b: &mut Brep,
    region: Option<RegionId>,
    surface: Option<Surface>,
    uv_domain: &Extent2d,
    fenv: &mut FaceBuildEnv<'_, '_>,
) -> Result<FaceInRegion> {
    create_face_in_region_from_surface_impl(
        k, b, region, surface, uv_domain, fenv, false, None, None,
    )
}

/// [`create_face_in_region_from_surface`] with strict vertex matching (comparing against
/// `vertex_tolerance` rather than `2 * zone_tol`) for narrow linear-sweep walls in
/// `(zone_tol, 2 * zone_tol]`.
pub(crate) fn create_face_in_region_from_surface_strict(
    k: &mut Kernel,
    b: &mut Brep,
    region: Option<RegionId>,
    surface: Option<Surface>,
    uv_domain: &Extent2d,
    fenv: &mut FaceBuildEnv<'_, '_>,
) -> Result<FaceInRegion> {
    create_face_in_region_from_surface_impl(
        k, b, region, surface, uv_domain, fenv, true, None, None,
    )
}

#[allow(clippy::too_many_arguments)]
fn create_face_in_region_from_surface_impl(
    k: &mut Kernel,
    b: &mut Brep,
    region: Option<RegionId>,
    surface: Option<Surface>,
    uv_domain: &Extent2d,
    fenv: &mut FaceBuildEnv<'_, '_>,
    strict_vertex_tol: bool,
    side: Option<(usize, Curve)>,
    outside: Option<OrientType>,
) -> Result<FaceInRegion> {
    // check inputs
    let surface = surface.ok_or_else(|| failure(TopologyFailure::NoSurfaceGiven))?;

    // Check for region default.
    let region = region.or_else(|| b.infinite_region());

    // check input - crUVDomain contained within the pSurface->GetNaturalUVDomain()
    if !uv_domain.is_contained_by(&surface.natural_uv_domain_with_nurb(k)?, EFF_ZERO) {
        return Err(failure(TopologyFailure::UvDomainOutsideSurface));
    }

    with_editing(b, |b| {
        // get NewFace's Naturally Trimmed OuterLoop
        let mut natural =
            surface.create_natural_uv_trim_curves(k, uv_domain, SurfParamType::U, false)?;
        if let Some((index, curve)) = side {
            *natural
                .curves_3d
                .get_mut(index)
                .ok_or_else(|| invalid("no such side of the natural trim loop"))? = curve;
        }

        // UV curves must be parameterized the same as their Edges, which will be the
        // same as the 3d curves.
        let mut uv_curves: Vec<Curve> = Vec::new();
        for (ii, mut uv) in natural.uv_curves.into_iter().enumerate() {
            let crv_domain = at(&natural.curves_3d, ii)?.natural_interval();
            uv.edit_parameterization(&crv_domain)?;
            // Off a plane store the line's degree-one spline between the domain's own corners
            // over the same interval, evaluated without the analytic line's rounding. The trim
            // bounds enclose only an exactly evaluated trim (`TrimPair::of`); a UV line's
            // rounding is carried to its surface on a plane alone (`line_trim_data`), so
            // there the line itself stays.
            if matches!(surface.kind(), SurfaceKind::Plane(_)) {
                uv_curves.push(Curve::from(uv));
                continue;
            }
            let mut spline = uv.base_with_nurb()?.into_owned();
            // (a side runs from corner to corner, but the line stores its start and a vector,
            // whose sum can round past the domain)
            let (lo, hi) = (uv_domain.min(), uv_domain.max());
            for cp in spline.get_or_create_gw_nurb()?.cpts_mut() {
                cp.x = nearer(cp.x, lo.x, hi.x);
                cp.y = nearer(cp.y, lo.y, hi.y);
            }
            uv_curves.push(Curve::from(spline));
        }

        // Not upstream (WR-722): the natural iso-line pcurves are the edge uses' trims
        // (`pbOptCrvOnSurf` set), where upstream drops them and projects each edge's
        // curve again later, a fit that can choose another singular parameter. A side whose
        // 3D curve is itself a fit has no exact trim to keep, and one that does not lift
        // cannot be matched to its edge: such a face takes upstream's way.
        let on_a_definition = surface.procedural_definition().is_some();
        let keep = (natural_sides_are_exact(&surface)
            && (!on_a_definition || natural_sides_lift(k, &surface, &uv_curves)?))
        .then_some(true);

        // the old algorithm (sbUseOldAlgorithm is a constexpr TRUE)
        let n = natural.curves_3d.len();
        let input = FaceCurvesInput {
            loops: vec![n],
            curves_3d: Some(natural.curves_3d.into_iter().map(Some).collect()),
            uv_curves: Some(uv_curves),
            orientations: natural.orients,
            loop_points: Vec::new(),
        };
        let made = if strict_vertex_tol {
            p7::make_face_with_curves_strict(
                k,
                b,
                region,
                input,
                surface,
                uv_domain,
                OrientType::Same,
                keep,
                fenv.this_face,
                fenv.env,
            )
        } else {
            p7::make_face_with_curves_outside(
                k,
                b,
                region,
                input,
                surface,
                uv_domain,
                OrientType::Same,
                keep,
                outside,
                fenv.this_face,
                fenv.env,
            )
        }
        .map_err(caused(|class| TopologyFailure::FaceNotMade { class }))?;

        // set m_bRectangularTrim = TRUE
        let face = made
            .face
            .ok_or_else(|| invalid("MakeFaceWithCurves made no face"))?;
        b.face_mut(face)?.rectangular_trim = 1;

        Ok(FaceInRegion {
            shell: made.shell,
            face,
        })
    })
}

/// Whether the 3D curve of each natural side of `surface` is its iso curve itself, read off
/// its net or its analytic form, and not a fit to it: [`Surface::create_iso_parametric_curve`]
/// approximates the iso curves of an offset, curve-bounded, STEP or volume surface, on a
/// parameter of the fit's own.
fn natural_sides_are_exact(surface: &Surface) -> bool {
    !matches!(
        surface.kind(),
        SurfaceKind::OffsetSurface(_)
            | SurfaceKind::CurveBounded(_)
            | SurfaceKind::Step(_)
            | SurfaceKind::SrfInVolume(_)
    )
}

/// Whether each of `sides`, the natural sides' UV curves on a net kept for a definition, lifts
/// to a point and a tangent at its middle, where a trim is matched to its edge
/// ([`face2::find_best_uv_curve`]). A definition need not have a section along a side: a round
/// can run out there.
fn natural_sides_lift(k: &Kernel, surface: &Surface, sides: &[Curve]) -> Result<bool> {
    for side in sides {
        let (uv, on) = (
            side.clone_for_evaluation()?,
            surface.clone_for_evaluation()?,
        );
        let lifted = CrvOnSurf::new(k, uv, on, None, 0)
            .and_then(|c| c.evaluate(k, c.natural_interval().evaluate(0.5), 1, true, true));
        if ignored(lifted)?.is_none() {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The one of `lo` and `hi` nearer to `x`.
fn nearer(x: f64, lo: f64, hi: f64) -> f64 {
    if (x - lo).abs() <= (x - hi).abs() {
        lo
    } else {
        hi
    }
}

/// `CreateFaceFromSurface`: [`create_face_in_region_from_surface`] in the infinite
/// region; the new face.
///
/// # Errors
///
/// Those of [`create_face_in_region_from_surface`].
pub fn create_face_from_surface(
    k: &mut Kernel,
    b: &mut Brep,
    surface: Option<Surface>,
    uv_domain: &Extent2d,
    fenv: &mut FaceBuildEnv<'_, '_>,
) -> Result<FaceId> {
    let region = b.infinite_region();
    Ok(create_face_in_region_from_surface(k, b, region, surface, uv_domain, fenv)?.face)
}

/// [`create_face_from_surface`] of a closed surface whose face closes a solid by itself
/// (a whole sphere or torus in an empty B-rep), the face use of orientation `outside`
/// (relative to the surface) lying outside that solid as its maker knows: the region the
/// face splits off is told apart from the infinite one without a ray
/// ([`crate::topology::brep::p6::FaceSurfaceTransfer::with_outside`]). Not upstream.
///
/// # Errors
///
/// Those of [`create_face_in_region_from_surface`].
pub(crate) fn create_face_from_surface_outside(
    k: &mut Kernel,
    b: &mut Brep,
    surface: Surface,
    uv_domain: &Extent2d,
    outside: Option<OrientType>,
    fenv: &mut FaceBuildEnv<'_, '_>,
) -> Result<FaceId> {
    let region = b.infinite_region();
    let made = create_face_in_region_from_surface_impl(
        k,
        b,
        region,
        Some(surface),
        uv_domain,
        fenv,
        false,
        None,
        outside,
    )?;
    Ok(made.face)
}

/// [`create_face_from_surface`] with the edge of natural side `side` (counted as
/// [`Surface::create_natural_uv_trim_curves`] gives them, from the `U` minimum side) on
/// `curve` instead of the side's iso curve; its pcurve is parameterized as `curve`. The caller
/// holds `curve` to be that iso curve with other spans (SolidCraft change, #26829: a drafted
/// wall's edge on the profile plane is the profile's own curve, not its rail refined onto the
/// offset's knots).
///
/// # Errors
///
/// Those of [`create_face_in_region_from_surface`]; `InvalidInput` for a side the natural
/// loop does not have.
pub(crate) fn create_face_from_surface_with_side(
    k: &mut Kernel,
    b: &mut Brep,
    surface: Surface,
    uv_domain: &Extent2d,
    side: usize,
    curve: Curve,
    fenv: &mut FaceBuildEnv<'_, '_>,
) -> Result<FaceId> {
    let region = b.infinite_region();
    let made = create_face_in_region_from_surface_impl(
        k,
        b,
        region,
        Some(surface),
        uv_domain,
        fenv,
        false,
        Some((side, curve)),
        None,
    )?;
    Ok(made.face)
}

// ---- CreateFacesFromSurface -----------------------------------------------------------

/// `CreateFacesFromSurface`: the faces of `surface` split at its knots of continuity
/// `continuity` or less (`U` first, then each piece in `V`; knots on a piece's boundary
/// within `SM_EFF_ZERO_SQRT` are skipped), each made by
/// [`create_face_in_region_from_surface`] over its natural domain in the infinite
/// region. `uv_domain` is not used (upstream: `NotUsed`).
///
/// # Errors
///
/// `SM_ERR_NULL_POINTER` without surface; those of `FindKnotsByMaxContinuity`,
/// `SplitAt` and [`create_face_in_region_from_surface`].
pub fn create_faces_from_surface(
    k: &mut Kernel,
    b: &mut Brep,
    surface: Option<Surface>,
    uv_domain: &Extent2d,
    continuity: ContinuityType,
    fenv: &mut FaceBuildEnv<'_, '_>,
) -> Result<Vec<FaceId>> {
    create_faces_from_surface_within(k, b, surface, uv_domain, continuity, None, &[], None, fenv)
}

/// Not upstream: [`create_faces_from_surface`] with, for `Some(angle_deg)`, the surface's
/// tangent directions at the given section `vertices` in V taken as one only where they
/// differ by no more than `angle_deg` degrees. Other knots retain the ordinary continuity
/// rule, including every knot in U (across sections).
///
/// With `Some((d, left_out))` for `leave_out_lines`, a piece within `d` of one straight line gets
/// no face and is added to `left_out`, after the number of faces made before it
/// (`net_on_a_line`): it has no area. Where every piece is such a line none is left out, and the
/// surface is taken as it is with `None`: refused, or, where one of its directions vanishes at a
/// point the degeneracy test samples, made a face of no area, which the full check refuses.
///
/// # Errors
///
/// Those of [`create_faces_from_surface`].
pub fn create_faces_from_surface_within(
    k: &mut Kernel,
    b: &mut Brep,
    surface: Option<Surface>,
    uv_domain: &Extent2d,
    continuity: ContinuityType,
    angle_deg: Option<f64>,
    vertices: &[f64],
    leave_out_lines: Option<(f64, &mut Vec<(usize, Surface)>)>,
    fenv: &mut FaceBuildEnv<'_, '_>,
) -> Result<Vec<FaceId>> {
    let _ = uv_domain; // SM_REF1(crUVDomain)
    let surface = surface.ok_or_else(|| failure(TopologyFailure::NoSurfaceGiven))?;
    let mut new_faces = Vec::new();

    with_editing(b, |b| {
        // find surface knots where continuity is less than or equal to the given one
        let (u_knots, mut v_knots) = surface.find_knots_by_max_continuity(k, continuity, false)?;
        if !vertices.is_empty() {
            let (_, corners) =
                surface.find_knots_by_max_continuity_within(k, continuity, false, angle_deg)?;
            v_knots.extend(corners.into_iter().filter(|v| vertices.contains(v)));
            v_knots.sort_by(f64::total_cmp);
            v_knots.dedup();
        }

        let mut splitted: Vec<Surface> = Vec::new();
        if u_knots.is_empty() {
            splitted.push(surface);
        } else {
            let mut sur = surface;
            for &param in &u_knots {
                let dom = sur.natural_uv_domain_with_nurb(k)?;
                let ivl = Extent1d::from_min_max(dom.min().x, dom.max().x);
                if ivl.is_value_on_boundary(param, EFF_ZERO_SQRT).0 {
                    continue;
                }
                let (l, r) = sur.split_at(k, param, SurfParamType::U)?;
                splitted.push(l);
                sur = r;
            }
            splitted.push(sur);
        }

        let mut sub_patches: Vec<Surface> = Vec::new();
        if v_knots.is_empty() {
            sub_patches.append(&mut splitted);
        } else {
            for mut sur in splitted {
                for &param in &v_knots {
                    let dom = sur.natural_uv_domain_with_nurb(k)?;
                    let ivl = Extent1d::from_min_max(dom.min().y, dom.max().y);
                    if ivl.is_value_on_boundary(param, EFF_ZERO_SQRT).0 {
                        continue;
                    }
                    let (l, r) = sur.split_at(k, param, SurfParamType::V)?;
                    sub_patches.push(l);
                    sur = r;
                }
                sub_patches.push(sur);
            }
        }

        // A pole can be internal to an otherwise G1 patch. Keep that collapsed
        // rail on a face boundary, even when the profile's seam is elsewhere.
        let mut parts = Vec::new();
        for srf in sub_patches {
            parts.extend(split_pole_lines(k, srf, b.tolerance())?);
        }
        let mut leave_out_lines =
            leave_out_lines.filter(|(d, _)| !parts.iter().all(|part| net_on_a_line(part, *d)));
        for part in parts {
            if let Some((d, left_out)) = &mut leave_out_lines {
                if net_on_a_line(&part, *d) {
                    left_out.push((new_faces.len(), part));
                    continue;
                }
            }
            let dom = part.natural_uv_domain_with_nurb(k)?;
            let region = b.infinite_region();
            let made = create_face_in_region_from_surface(k, b, region, Some(part), &dom, fenv)?;
            new_faces.push(made.face);
        }
        Ok(())
    })?;
    Ok(new_faces)
}

/// Split collapsed interior knot iso curves after the ordinary continuity splits.
/// On the whole sweep a rail may move along lines and collapse only at a bend.
/// A patch whose iso curves collapse at every knot in a direction, its first and
/// last included, is thinner than the tolerance across that direction: it has no
/// pole there to keep on a boundary, and it is left whole.
fn split_pole_lines(k: &Kernel, surface: Surface, tolerance: f64) -> Result<Vec<Surface>> {
    let mut parts = vec![surface];
    for direction in [SurfParamType::U, SurfParamType::V] {
        let mut split = Vec::new();
        for mut part in parts {
            let mut poles = Vec::new();
            if let SurfaceKind::BSpline(net) = part.kind() {
                let (knots, _) = net.knots(direction, None)?;
                let mut collapsed = Vec::new();
                for &parameter in &knots {
                    collapsed.push(iso_collapses(k, net, direction, parameter, tolerance)?);
                }
                if !collapsed.iter().all(|&c| c) {
                    let last = knots.len().saturating_sub(1);
                    for (index, (&parameter, &c)) in knots.iter().zip(&collapsed).enumerate() {
                        if c && index > 0 && index < last {
                            poles.push(parameter);
                        }
                    }
                }
            }
            for parameter in poles {
                let (left, right) = part.split_at(k, parameter, direction)?;
                split.push(left);
                part = right;
            }
            split.push(part);
        }
        parts = split;
    }
    Ok(parts)
}

/// Whether the iso curve of `net` at `parameter` in `direction` lies within `tolerance`
/// of one point. Positive rational basis functions sum to one, so the control points
/// bound the entire iso curve, including between knots.
fn iso_collapses(
    k: &Kernel,
    net: &crate::nurbs::b_spline_surface::BSplineSurface,
    direction: SurfParamType,
    parameter: f64,
    tolerance: f64,
) -> Result<bool> {
    use crate::nurbs::b_spline_surface::p2::IsoCurveOptions;

    let iso = net
        .create_iso_parametric_curve(k, direction, parameter, IsoCurveOptions::default())?
        .curve
        .canonical()?;
    let Some(anchor) = iso.control_points.first() else {
        return Ok(false);
    };
    Ok(iso.weights.iter().all(|w| w.is_finite() && *w > 0.0)
        && iso.control_points.iter().all(|p| {
            let gap = anchor.distance(*p);
            gap.is_finite() && gap <= tolerance
        }))
}

// ---- CreatePlanarFaceWith3DCurves -----------------------------------------------------

/// `CreatePlanarFaceWith3DCurves`: makes one face per outer loop of the coplanar
/// `curves` (any order and orientation) on the plane through them
/// ([`Surface::create_plane_with_3d_curves`] with `tol_3d`), each with its inner
/// loops as holes, through [`p7::make_face_with_curves`] in `region` (the infinite
/// region for `None`); returns the first face (`None` without outer loops).
///
/// # Errors
///
/// `SM_ERR` when the plane fails (open, degenerate or non-coplanar curves); those of
/// `MakeFaceWithCurves`.
pub fn create_planar_face_with_3d_curves(
    k: &mut Kernel,
    b: &mut Brep,
    region: Option<RegionId>,
    curves: &[Curve],
    tol_3d: f64,
    fenv: &mut FaceBuildEnv<'_, '_>,
) -> Result<Option<FaceId>> {
    planar_face_with_3d_curves(k, b, region, curves, tol_3d, false, fenv)
}

/// [`create_planar_face_with_3d_curves`] of curves that run end to end by construction, made
/// through [`p7::make_face_with_curves_strict`]: an edge longer than the tolerance keeps its
/// two vertices, where matching them within twice the tolerance made one of them (#32256, the
/// far cap of a drafted extrusion 0.00002 wide). Not upstream.
///
/// # Errors
///
/// Those of [`create_planar_face_with_3d_curves`].
pub(crate) fn create_planar_face_with_exact_3d_curves(
    k: &mut Kernel,
    b: &mut Brep,
    region: Option<RegionId>,
    curves: &[Curve],
    tol_3d: f64,
    fenv: &mut FaceBuildEnv<'_, '_>,
) -> Result<Option<FaceId>> {
    planar_face_with_3d_curves(k, b, region, curves, tol_3d, true, fenv)
}

/// [`create_planar_face_with_3d_curves`], or with `exact`
/// [`create_planar_face_with_exact_3d_curves`].
fn planar_face_with_3d_curves(
    k: &mut Kernel,
    b: &mut Brep,
    region: Option<RegionId>,
    curves: &[Curve],
    tol_3d: f64,
    exact: bool,
    fenv: &mut FaceBuildEnv<'_, '_>,
) -> Result<Option<FaceId>> {
    // Check for region default.
    let region = region.or_else(|| b.infinite_region());

    // create the plane - returns an error for open, degenerate, or nonCoplanar curves
    let plane = Surface::create_plane_with_3d_curves(k, curves, tol_3d).map_err(plane_failed)?;
    let plane_domain = plane.plane.natural_uv_domain_with_nurb(k)?;

    let mut next_loop = 0usize;
    let mut next_curve = 0usize;
    let mut new_faces: Vec<FaceId> = Vec::new();
    for &this_num_loops in &plane.outer_loop_counts {
        let mut this_loops: Vec<usize> = Vec::new();
        let mut this_curves: Vec<Option<Curve>> = Vec::new();
        let mut this_orients: Vec<OrientType> = Vec::new();
        for _ in 0..this_num_loops {
            let num_curves = *at(&plane.loop_counts, next_loop)?;
            next_loop += 1;
            this_loops.push(num_curves);
            for _ in 0..num_curves {
                let ci = *at(&plane.ordered_curves, next_curve)?;
                // the curve itself goes into the new edge upstream: an exact copy, not
                // the copy constructor (whose knot fix-up would change the curve)
                this_curves.push(Some(at(curves, ci)?.clone_for_evaluation()?));
                this_orients.push(*at(&plane.orients, next_curve)?);
                next_curve += 1;
            }
        }

        let input = FaceCurvesInput {
            loops: this_loops,
            curves_3d: Some(this_curves),
            uv_curves: None,
            orientations: this_orients,
            loop_points: Vec::new(),
        };
        // (one surface for every face upstream: each face gets a copy)
        let make = if exact {
            p7::make_face_with_curves_strict
        } else {
            p7::make_face_with_curves
        };
        let made = make(
            k,
            b,
            region,
            input,
            plane.plane.clone(),
            &plane_domain,
            OrientType::Same,
            None,
            fenv.this_face,
            fenv.env,
        )?;
        // (upstream adds the face pointer as is)
        new_faces.push(
            made.face
                .ok_or_else(|| invalid("MakeFaceWithCurves made no face"))?,
        );
    }
    Ok(new_faces.first().copied())
}

// ---- CreatePlanarFacesWith3DCurves ----------------------------------------------------

/// `CreatePlanarFacesWith3DCurves`: makes faces bounded by the closed loops of the
/// coplanar `curves` (any order and orientation, nested to any level: outer loops
/// surround faces, the loops directly inside them voids, and so on) on the plane
/// through them ([`Surface::create_plane_with_3d_curves`] with the B-rep tolerance),
/// through [`create_faces_with_curves`]. `tol_3d` is not used (upstream: `NotUsed`).
///
/// # Errors
///
/// `SM_ERR` when the plane fails; those of [`create_faces_with_curves`].
pub fn create_planar_faces_with_3d_curves(
    k: &mut Kernel,
    b: &mut Brep,
    region: Option<RegionId>,
    curves: &[Curve],
    tol_3d: f64,
    fenv: &mut FaceBuildEnv<'_, '_>,
) -> Result<Vec<FaceId>> {
    create_planar_faces_with_3d_curves_and_edges(k, b, region, curves, tol_3d, fenv)
        .map(|(faces, _)| faces)
}

/// The faces [`create_planar_faces_with_3d_curves_and_edges`] makes, and the edge made
/// from each curve with that curve's index.
pub type PlanarFacesAndEdges = (Vec<FaceId>, Vec<(EdgeId, usize)>);

/// [`create_planar_faces_with_3d_curves`], also returning the edge made from each
/// curve with that curve's index in `curves` (not upstream: the skin's face sources,
/// tangency-labs/solidcore#3139). The faces are those
/// [`create_planar_faces_with_3d_curves`] makes.
///
/// # Errors
///
/// Those of [`create_planar_faces_with_3d_curves`]; the edges add none (a curve that
/// made no edge is left out).
pub fn create_planar_faces_with_3d_curves_and_edges(
    k: &mut Kernel,
    b: &mut Brep,
    region: Option<RegionId>,
    curves: &[Curve],
    tol_3d: f64,
    fenv: &mut FaceBuildEnv<'_, '_>,
) -> Result<PlanarFacesAndEdges> {
    let _ = tol_3d; // SM_REF1(d3DToleranceArg)

    // Check for region default.
    let region = region.or_else(|| b.infinite_region());
    let tol = b.tolerance();

    // create the plane - fails for non-planar curves, degenerate curves, open loops,
    // spine points
    let plane = Surface::create_plane_with_3d_curves(k, curves, tol).map_err(plane_failed)?;

    let mut ordered: Vec<Option<Curve>> = Vec::new();
    for &ci in &plane.ordered_curves {
        // (the curves themselves go into the new edges upstream: exact copies)
        ordered.push(Some(at(curves, ci)?.clone_for_evaluation()?));
    }
    let made = create_faces_with_curves(
        k,
        b,
        region,
        &plane.loop_counts,
        Some(ordered),
        &plane.orients,
        Some(plane.plane),
        fenv,
    )?;
    // one entry per ordered curve, in order (create_faces_with_curves pushes one per curve);
    // were a count ever to differ, no edge is recorded, so the trace says `EdgeUntraced`
    // rather than give a wall another curve's index
    let edges = if made.curve_edges.len() == plane.ordered_curves.len() {
        made.curve_edges
            .iter()
            .zip(&plane.ordered_curves)
            .filter_map(|(&e, &ci)| e.map(|e| (e, ci)))
            .collect()
    } else {
        Vec::new()
    };
    Ok((made.faces, edges))
}

// ---- CreateFacesWithCurves ------------------------------------------------------------

/// `CreateFacesWithCurves`: makes faces on `surface` bounded by loops of 3D curves
/// (`loops` curves per loop, in any order and orientation; no touching loops, no vertex
/// loops). First a face over the surface's natural domain is made
/// ([`create_face_in_region_from_surface`]), then each loop's curves become edges in the
/// face its first point lies in ([`p5::make_edge_in_face`] between vertex loops), each
/// closed loop splitting off a face, and finally the natural face and the faces at odd
/// nesting levels are deleted (`sm_MarkLoopsToDelete`), with the natural boundary's
/// edges and vertices.
///
/// # Errors
///
/// `SM_ERR_NULL_POINTER` without curves or for a null curve; `SM_ERR` when the natural
/// face has more than one loop, a face is split before its loop is closed or not at
/// its end, or a deleted face is not one of the new faces; those of the callees;
/// [`SolidError::InvalidInput`] without surface or for arrays shorter than the loop
/// counts; [`SolidError::Unported`] (see the module docs).
#[allow(clippy::too_many_arguments, clippy::too_many_lines)] // one upstream routine
pub fn create_faces_with_curves(
    k: &mut Kernel,
    b: &mut Brep,
    region: Option<RegionId>,
    loops: &[usize],
    curves_3d: Option<Vec<Option<Curve>>>,
    orientations: &[OrientType],
    surface: Option<Surface>,
    fenv: &mut FaceBuildEnv<'_, '_>,
) -> Result<NewFaces> {
    // Check for region default.
    let region = region.or_else(|| b.infinite_region());

    with_editing(b, |b| {
        let mut out = NewFaces::default();
        let mut curves_3d = curves_3d.ok_or_else(|| {
            Failure::new(OP, TopologyFailure::NoCurveGiven)
                .with_status(SM_ERR_NULL_POINTER)
                .into_error()
        })?;
        let tol = b.tolerance();

        // First create the big face covering the whole surface.
        // (upstream reads pSurface->GetNaturalUVDomain() before its null check)
        let surface = surface.ok_or_else(|| invalid("no surface (upstream dereferences null)"))?;
        // Plane projection and vertex-sector queries use the authoritative use
        // lists. An observer could read the derived cache between edits, so only
        // an observer-free planar construction may defer it.
        let defer_boundary_cache = matches!(surface.kind(), SurfaceKind::Plane(_))
            && !fenv
                .env
                .context
                .as_deref()
                .is_some_and(crate::geom::context::Context::has_notify_observers);
        let natural = surface.natural_uv_domain_with_nurb(k)?;
        let big = create_face_in_region_from_surface(k, b, region, Some(surface), &natural, fenv)?;
        out.shell = big.shell;
        let new_face = big.face;

        let mut faces: Vec<Option<FaceId>> = vec![Some(new_face)];

        let face_loops = face2::loops(b, new_face, false, None)?;
        if face_loops.len() != 1 {
            return Err(defect(
                "the face made on the surface's natural domain has other than one loop, though \
                 its natural trim curves form one",
                crate::error::SM_ERR,
            ));
        }
        // The loop we will have to delete
        let big_loop = *at(&face_loops, 0)?;

        let mut face_caches: std::collections::BTreeMap<FaceId, qf2::FacePointCache> =
            std::collections::BTreeMap::new();
        let mut curve_total = 0usize;
        for &n_edges in loops {
            let mut v: Option<VertexId> = None; // the last vertex of the current loop
            let mut first_v: Option<VertexId> = None;
            let mut f: Option<FaceId> = None;

            let loop_result = (|| -> Result<()> {
                for jj in 0..n_edges {
                    let slot = curve_total + jj;
                    let curve = curves_3d
                        .get_mut(slot)
                        .ok_or_else(|| invalid("loop counts exceed the curves"))?
                        .take();
                    let last_edge = jj + 1 == n_edges;
                    let curve = curve.ok_or_else(|| failure(TopologyFailure::CurveSlotEmpty))?;

                    let ivl = curve.natural_interval();
                    let (start_param, end_param, orient) =
                        if *at(orientations, slot)? == OrientType::Opposite {
                            (ivl.max(), ivl.min(), OrientType::Opposite)
                        } else {
                            (ivl.min(), ivl.max(), OrientType::Same)
                        };
                    let start_pt = curve.evaluate_point(k, start_param)?;
                    let end_pt = curve.evaluate_point(k, end_param)?;

                    // find the face in which to create a new loop
                    let face = if let Some(face) = f {
                        face
                    } else {
                        {
                            if v.is_some() {
                                return Err(defect(
                                    "the loop has a vertex but no face, though the loop's face is \
                                 chosen with its first vertex",
                                    crate::error::SM_ERR,
                                ));
                            }
                            let face = if faces.len() == 1 {
                                new_face
                            } else {
                                let mut found = None;
                                for &f1 in faces.iter().flatten() {
                                    let mut pc = PointClassification::<EntityRef>::new(tol);
                                    if face_caches.get(&f1).is_none_or(|c| !c.is_fresh(b)) {
                                        face_caches.remove(&f1);
                                        if let Some(built) = qf2::FacePointCache::new(
                                            k,
                                            b,
                                            f1,
                                            true,
                                            "query::face::p1::point_3d_classify",
                                        )? {
                                            face_caches.insert(f1, built);
                                        }
                                    }
                                    let cache_ref = face_caches.get(&f1);
                                    qf1::point_3d_classify_cached(
                                        k,
                                        b,
                                        f1,
                                        start_pt,
                                        tol,
                                        false,
                                        &mut pc,
                                        qf1::Point3dClassifyOptions::default(),
                                        cache_ref,
                                    )?;
                                    if pc.point_class() == PointClassType::Face {
                                        found = Some(f1);
                                        break;
                                    }
                                }
                                // Drop any cached face invalidated by lazy mutations (e.g. trim
                                // creation or shared tolerance growth) during classification above.
                                face_caches.retain(|_, c| c.is_fresh(b));
                                // if face not found then use first "big" face
                                match found {
                                    Some(face) => face,
                                    None => faces.first().copied().flatten().ok_or_else(|| {
                                        defect(
                                            "the first new face is gone, though faces are deleted \
                                         only after every loop is made",
                                            SM_ERR_NULL_POINTER,
                                        )
                                    })?,
                                }
                            };
                            f = Some(face);

                            // Make the first vertex of the loop:
                            let (_loop, nv) = p9::make_vertex_loop(
                                b,
                                face,
                                start_pt,
                                OrientType::Opposite,
                                fenv.env,
                            )?;
                            vertex::set_tolerance(b, nv, tol, true, true)?;
                            v = Some(nv);
                            first_v = Some(nv);
                            face
                        }
                    };

                    // Make a new vertex if not the last edge (if last edge, take the first
                    // vertex of the loop)
                    let next_v = if last_edge {
                        first_v
                    } else {
                        let (_loop, nv) = p9::make_vertex_loop_with_boundary_cache(
                            b,
                            face,
                            end_pt,
                            OrientType::Opposite,
                            fenv.env,
                            defer_boundary_cache && jj > 0,
                        )?;
                        vertex::set_tolerance(b, nv, tol, true, true)?;
                        Some(nv)
                    };

                    // And the real action: make the edge for this curve:
                    let mut made = EdgeInFace::default();
                    let editing = b.editing_enabled();
                    p5::make_edge_in_face_with_boundary_cache(
                        k,
                        b,
                        editing,
                        Some(face),
                        v,
                        next_v,
                        curve,
                        None,
                        ivl,
                        orient,
                        tol,
                        &mut made,
                        Some(&mut *fenv.env),
                        (defer_boundary_cache && !last_edge).then_some(jj),
                    )?;
                    out.curve_edges.push(made.edge);

                    // A new face must be created when the loop exhausts:
                    if last_edge && made.face.is_none() {
                        return Err(failure(TopologyFailure::LoopSplitNoFace));
                    }
                    // Register any new face created:
                    if let Some(nf) = made.face {
                        // new face must not be created before the loop is exhausted
                        if !last_edge {
                            return Err(failure(TopologyFailure::LoopSplitFaceEarly));
                        }
                        faces.push(Some(nf));
                    }

                    // Update the current vertex:
                    v = next_v;
                }
                Ok(())
            })();
            if let Err(error) = loop_result {
                // The original error is the operation's outcome. If the private
                // partially built boundary is still walkable, restore its cache
                // before returning it to the caller.
                if defer_boundary_cache {
                    if let Some(face) = f {
                        let _ = p9::sync_face_cache(b, face);
                    }
                }
                return Err(error);
            }
            if let Some(target_face) = f {
                let target_synced = face_caches.get_mut(&target_face).is_some_and(|cache| {
                    cache.sync_after_disjoint_loop_append(
                        k,
                        b,
                        "query::face::p1::point_3d_classify",
                    )
                });
                if target_synced {
                    let mut stale = Vec::new();
                    for (&cached_f, cache) in &mut face_caches {
                        if cached_f != target_face && !cache.advance_stamps_for_untouched_face(b) {
                            stale.push(cached_f);
                        }
                    }
                    for stale_f in stale {
                        face_caches.remove(&stale_f);
                    }
                } else {
                    face_caches.clear();
                }
            } else {
                face_caches.clear();
            }
            curve_total += n_edges;
        }

        // What remains is deleting the superfluous faces
        let mut loops_to_delete: Vec<LoopId> = Vec::new();
        p1::mark_loops_to_delete(b, &mut loops_to_delete, big_loop, 0)?;

        for &l in &loops_to_delete {
            let face = loopuse::loop_face(b, l)?.ok_or_else(|| {
                defect(
                    "a loop to delete has no face, though the marking walks loops through \
                     their faces",
                    SM_ERR_NULL_POINTER,
                )
            })?;
            let loop_edges = loopuse::loop_edges(b, l)?;
            let loop_vertices = loopuse::loop_vertices(b, l)?;

            p3::delete_face(
                k,
                b,
                fenv.env,
                fenv.marks,
                face,
                DeleteFaceOptions {
                    delete_edges_vertices: false,
                    do_region_nesting: true,
                    region_to_keep: None,
                },
            )?;

            let Some(slot) = faces.iter_mut().find(|x| **x == Some(face)) else {
                return Err(defect(
                    "the marking from the natural face's loop reached a face this call did not \
                     make, though it crosses only the edges this call made",
                    crate::error::SM_ERR,
                ));
            };
            *slot = None;

            // For the outermost loop, the edges and vertices need to be deleted too:
            if l == big_loop {
                for e in loop_edges.into_iter().flatten() {
                    delete_edge(k, b, fenv.env, e)?;
                }
                for v in loop_vertices.into_iter().flatten() {
                    delete_vertex(k, b, fenv.env, v)?;
                }
            }
        }

        // Sort out which face remained:
        out.faces = faces.into_iter().flatten().collect();
        Ok(out)
    })
}

// ---- MakeFacesWithCurves --------------------------------------------------------------

/// `MakeFacesWithCurves`: [`p7::make_face_with_curves`] on `surface` (over `uv_domain`,
/// `orientation`) when the surface has no `C0` knots; otherwise the surface is split at
/// its creases (in `U` when it has `U` creases, else in `V`; a piece split in `U` that
/// keeps a `V` crease is split again in `V`, #31814), the loop curves are split
/// where the crease iso curves cross them and the crossing iso curve segments are
/// inserted into the loops, each loop is assigned to the sub-patch containing it, and
/// one face is made per outer loop group of each sub-patch (failures skipped). With
/// UV curves the loops are in UV and the iso curves are UV lines. In the split case each
/// vertex loop point goes to the first face made on the piece it lies on
/// ([`loop_points_by_piece`]; upstream: to the first face made, solidcraft#31818).
///
/// # Errors
///
/// Those of `FindKnotsByMaxContinuity`; in the split case `SM_ERR_INVALID_INPUT`
/// without curves, those of `SplitAt`, [`TopologyFailure::LoopPointOffSurface`] for a
/// vertex loop point on no piece with a loop; else those of `MakeFaceWithCurves`;
/// [`SolidError::InvalidInput`] (see the module docs); [`SolidError::Unported`].
#[allow(clippy::too_many_arguments, clippy::too_many_lines)] // one upstream routine
pub fn make_faces_with_curves(
    k: &mut Kernel,
    b: &mut Brep,
    region: Option<RegionId>,
    input: FaceCurvesInput,
    surface: Surface,
    uv_domain: &Extent2d,
    orientation: OrientType,
    fenv: &mut FaceBuildEnv<'_, '_>,
) -> Result<NewFaces> {
    let mut out = NewFaces::default();

    // set input region (NULL = infinite region)
    let region = region.or_else(|| b.infinite_region());

    // Check continuity of the surface
    let (u_knots, v_knots) = surface.find_knots_by_max_continuity(k, ContinuityType::C0, false)?;

    // when no discontinuities
    if u_knots.is_empty() && v_knots.is_empty() {
        let made = p7::make_face_with_curves(
            k,
            b,
            region,
            input,
            surface,
            uv_domain,
            orientation,
            None,
            fenv.this_face,
            fenv.env,
        )?;
        out.region = made.region;
        out.shell = made.shell;
        out.faces.extend(made.face);
        return Ok(out);
    }

    // splitting at creases (C0 knots): U splits if any, else V splits
    let srf_dir = if u_knots.is_empty() {
        SurfParamType::V
    } else {
        SurfParamType::U
    };
    let knots_at_split = if u_knots.is_empty() { v_knots } else { u_knots };
    // (upstream asks the B-rep's context, there this model's: the zone tolerance of
    // this B-rep's own model size estimate)
    let zone_tol = tol::brep_size_zone_tol_3d(k, b);
    let curve_dim: u32 = if input.uv_curves.is_some() { 2 } else { 3 };

    // The curve store of the SmCurveLoops (its curves are keys into it).
    let FaceCurvesInput {
        loops: curve_loop_counts,
        curves_3d,
        uv_curves,
        orientations,
        loop_points,
    } = input;
    let mut store: Vec<Curve> = Vec::new();
    let mut loops = {
        let (uv_keys, keys_3d) = if let Some(uv) = uv_curves {
            let keys: Vec<CurveKey> = (0..uv.len()).map(CurveKey).collect();
            store.extend(uv);
            (Some(keys), None)
        } else if let Some(c3) = curves_3d {
            let mut keys = Vec::new();
            for c in c3 {
                // (a null curve is read through the SmCurveLoops upstream)
                let c = c.ok_or_else(|| invalid("null 3D curve (upstream dereferences null)"))?;
                keys.push(CurveKey(store.len()));
                store.push(c);
            }
            (None, Some(keys))
        } else {
            (None, None)
        };
        CurveLoops::from_loops(
            &curve_loop_counts,
            uv_keys.as_deref(),
            keys_3d.as_deref(),
            &orientations,
        )
    };
    // check state - valid sCurveLoops data structure
    if !loops.is_valid() {
        return Err(failure(TopologyFailure::CurveLoopsInvalid));
    }

    // Create iso curves at each discontinuity.
    let mut iso_keys: Vec<CurveKey> = Vec::new();
    for &knot in &knots_at_split {
        let iso = if curve_dim == 2 {
            let du = uv_domain.u_interval();
            let dv = uv_domain.v_interval();
            let (lo, hi) = if srf_dir == SurfParamType::U {
                (
                    Point3::new(knot, dv.min(), 0.0),
                    Point3::new(knot, dv.max(), 0.0),
                )
            } else {
                (
                    Point3::new(du.min(), knot, 0.0),
                    Point3::new(du.max(), knot, 0.0),
                )
            };
            Curve::from(Line::from_points(lo, hi, 2))
        } else {
            // (status ignored upstream: a failed curve leaves a null pointer that is
            // intersected next; fork 60a8a51 passes it on)
            surface
                .create_iso_parametric_curve(k, srf_dir, knot, 0.0, None, false)?
                .curve
        };
        iso_keys.push(CurveKey(store.len()));
        store.push(iso);
    }

    // Intersect each iso curve with each input Loop curve. (The list is linked
    // backwards upstream: the last iso curve heads it.)
    let xsect_tol = tol::xsect_tol_3d_from_zones(
        k,
        tol::zone_tol_3d(k, SmallTopoType::NormalSize),
        tol::zone_tol_3d(k, SmallTopoType::NormalSize),
    );
    let mut crv_ints: Vec<CurveIntersections> = Vec::new();
    for (ii, &iso_key) in iso_keys.iter().enumerate() {
        let knot = *at(&knots_at_split, ii)?;
        let mut ci = CurveIntersections::new(Some(iso_key), srf_dir, knot);
        let iso = store.get(iso_key.0).ok_or_else(|| invalid("curve store"))?;
        let iso_domain = iso.natural_interval();
        let mut loop_start = 0usize;
        for &count in &curve_loop_counts {
            for kk in loop_start..loop_start + count {
                let loop_key = *at(&loops.curves, kk)?;
                let loop_curve = store
                    .get(loop_key.0)
                    .ok_or_else(|| invalid("curve store"))?;
                let crv_domain = loop_curve.natural_interval();
                // Intersect the curves (status ignored upstream).
                let mut sols = iso.global_curve_intersect::<LoopObject>(
                    k,
                    &iso_domain,
                    loop_curve,
                    &crv_domain,
                    xsect_tol,
                    &CurveIntersectOptions::default(),
                )?;
                for ll in 0..sols.len() {
                    if let Some(s) = sols.get_mut(ll) {
                        s.objects[0] = Some(LoopObject::Curve(iso_key));
                        s.objects[1] = Some(LoopObject::Curve(loop_key));
                    }
                }
                ci.solutions.append(&sols);
            }
            loop_start += count;
        }
        crv_ints.push(ci);
    }
    crv_ints.reverse();

    // For each intersection inside a loop curve: split the loop curve there.
    for ci_index in 0..crv_ints.len() {
        let mut jj = 0usize;
        while jj < crv_ints.get(ci_index).map_or(0, |c| c.solutions.len()) {
            let Some(sol) = crv_ints
                .get(ci_index)
                .and_then(|c| c.solutions.get(jj))
                .copied()
            else {
                break;
            };
            jj += 1;
            // Skip unexpected NULL pLoopCrvs (SE(SM_ERR): status only)
            let Some(LoopObject::Curve(loop_key)) = sol.objects[1] else {
                continue;
            };
            let loop_crv = store
                .get(loop_key.0)
                .ok_or_else(|| invalid("curve store"))?;
            let loop_ivl = loop_crv.natural_interval();
            let param = sol.start.parameters[1];
            let tol_1d = map_curve_tol_to_1d(k, loop_crv, zone_tol, param)?;

            // when the parameter is strictly inside the loop curve: split it
            if loop_ivl.contains_value(param, -tol_1d) {
                let new_curve = {
                    let c = store
                        .get_mut(loop_key.0)
                        .ok_or_else(|| invalid("curve store"))?;
                    // (status ignored upstream: a null new curve then goes into the loops;
                    // fork 60a8a51 passes it on)
                    c.create_by_split_curve(k, param)?
                };
                let new_key = CurveKey(store.len());
                store.push(new_curve);

                // insert the split LoopCurve children into the loops (status ignored
                // upstream; passed on here, WR-658)
                loops.insert_into_loops(new_key, loop_key)?;

                // add new Solution for the new curve to SolArray
                let mut new_sol = sol;
                new_sol.objects[1] = Some(LoopObject::Curve(new_key));
                if let Some(c) = crv_ints.get_mut(ci_index) {
                    c.solutions.insert_at(jj, &new_sol, 1);
                }

                // other intersections on the loop curve may now be on the new part
                ignore_status(loops.update_solution_objects(
                    k,
                    &store,
                    &mut crv_ints,
                    loop_key,
                    new_key,
                    zone_tol,
                ))?;
            }
        }
    }

    // For each iso curve, pair its sorted intersections into the iso segments that
    // split the loops.
    for ci_index in 0..crv_ints.len() {
        let Some(ci) = crv_ints.get(ci_index).cloned() else {
            break;
        };
        let mut new_sols: SolutionArray<LoopObject> = SolutionArray::new();
        for ii in 0..ci.solutions.len() {
            if let Some(s) = ci.solutions.get(ii) {
                // (IsEqual reads the natural intervals of the solutions' curves)
                ignore_status(new_sols.add_sorted_solution_in(
                    s,
                    SortKey::ByFirstParameter,
                    &StoreDomains(&store),
                ))?;
            }
        }
        let iso_key = ci
            .iso_curve
            .ok_or_else(|| invalid("intersections without iso curve"))?;
        let mut seg = IsoXSectSegment::new(iso_key);
        let mut in_segment = false;

        let n = new_sols.len();
        let mut ii = 0usize;
        while ii < n {
            // check state - ii index is in sNewSolArray bounds
            if ii + 1 >= n {
                break;
            }
            let (Some(sol1), Some(sol2)) =
                (new_sols.get(ii).copied(), new_sols.get(ii + 1).copied())
            else {
                break;
            };
            // processing two consecutive intersections
            ii += 1;
            'pair: {
                // skip Range solutions
                if sol1.solution_type == SolutionType::RangeOfValues
                    || sol2.solution_type == SolutionType::RangeOfValues
                {
                    break 'pair;
                }
                let iso_param1 = sol1.start.parameters[0];
                let crv_param1 = sol1.start.parameters[1];
                let crv_param2 = sol2.start.parameters[1];

                // skip tangent intersections
                let Some(LoopObject::Curve(lc1)) = sol1.objects[1] else {
                    break 'pair;
                };
                let Some(LoopObject::Curve(lc2)) = sol2.objects[1] else {
                    break 'pair;
                };
                if loops.is_same_side_intersection(
                    k, &store, lc1, crv_param1, &ci, &surface, uv_domain, zone_tol,
                )? {
                    break 'pair;
                }
                if loops.is_same_side_intersection(
                    k, &store, lc2, crv_param2, &ci, &surface, uv_domain, zone_tol,
                )? {
                    break 'pair;
                }

                // Get CurveLoop's indices for the LoopCrvs
                let Some(indx1) = loops.curves.iter().position(|&c| c == lc1) else {
                    break 'pair;
                };
                let Some(indx2) = loops.curves.iter().position(|&c| c == lc2) else {
                    break 'pair;
                };

                if in_segment {
                    // Exiting a usable segment of the iso curve
                    let (enter, leave) = match loops.find_entering_and_leaving(indx1, indx2) {
                        Ok(x) => x,
                        Err(e) if e.is_unported_or_cancelled() => return Err(e),
                        Err(_) => break 'pair,
                    };
                    seg.end_enter = enter;
                    seg.end_leave = leave;
                    if iso_param1 > seg.interval.min() {
                        seg.interval.set_max(iso_param1)?;
                        seg.orient = OrientType::Same;
                    } else {
                        seg.interval.set_min(iso_param1)?;
                        seg.orient = OrientType::Opposite;
                    }
                    // the segment is complete - insert it into the loops
                    ignore_status(loops.insert_iso_xsect_segment(k, &mut store, &mut seg))?;
                    in_segment = false;
                } else {
                    // Entering a usable segment of the iso curve
                    let (enter, leave) = match loops.find_entering_and_leaving(indx1, indx2) {
                        Ok(x) => x,
                        Err(e) if e.is_unported_or_cancelled() => return Err(e),
                        Err(_) => break 'pair,
                    };
                    seg.start_enter = enter;
                    seg.start_leave = leave;
                    seg.interval.set_min_max(iso_param1, iso_param1)?;
                    in_segment = true;
                }
            }
            ii += 1;
        }
    }

    // Split surface into sub-patches at its creases.
    let mut sub_patches: Vec<Surface> = Vec::new();
    let mut to_split: Option<Surface> = None;
    for &param in &knots_at_split {
        let (l, r) = to_split
            .as_ref()
            .unwrap_or(&surface)
            .split_at(k, param, srf_dir)?;
        // save all Left split children; continue splitting the right one
        sub_patches.push(l);
        to_split = Some(r);
    }
    // Add in the last right child.
    sub_patches.extend(to_split);

    // Associate each curve loop with a surface patch.
    let num_sub_patches = sub_patches.len();
    let num_loops = loops.loop_counts.len();
    let unassigned = num_sub_patches + 2;
    let mut which_sub_patch: Vec<usize> = vec![unassigned; num_loops];
    let dir_uv = if srf_dir == SurfParamType::V {
        Vec2::new(0.0, 1.0)
    } else {
        Vec2::new(1.0, 0.0)
    };
    let mut loop_start = 0usize;
    for ii in 0..num_loops {
        let num_loop_curves = *at(&loops.loop_counts, ii)?;
        let mut found_patch = false;
        // the seam curve was put in as the first loop curve
        let start_idx = if num_loop_curves > 1 {
            loop_start + 1
        } else {
            loop_start
        };
        for jj in start_idx..loop_start + num_loop_curves {
            let key = *at(&loops.curves, jj)?;
            let loop_curve = store.get(key.0).ok_or_else(|| invalid("curve store"))?;
            let crv_domain = loop_curve.natural_interval();
            // near MidPt evaluation (status ignored upstream, which keeps the previous
            // point; fork 60a8a51 passes it on: `SER`)
            let pt = loop_curve.evaluate_point(k, crv_domain.evaluate(0.48))?;
            let mut pt_uv = Point2::new(pt.x, pt.y);

            for (kk, sub) in sub_patches.iter().enumerate() {
                let sub_domain = sub.natural_uv_domain_with_nurb(k)?;
                if curve_dim == 3 {
                    let r = ignored(sub.drop_point::<LoopObject>(
                        k,
                        pt,
                        &sub_domain,
                        &DropPointOptions {
                            operation: SolverOperation::Intersect,
                            ..DropPointOptions::default()
                        },
                    ))?;
                    let Some(d) = r else { continue };
                    pt_uv = d.result_uv;
                    if !d.success || d.gap > zone_tol {
                        continue;
                    }
                }
                let param_domain = if srf_dir == SurfParamType::U {
                    sub_domain.u_interval()
                } else {
                    sub_domain.v_interval()
                };
                let param = if srf_dir == SurfParamType::U {
                    pt_uv.x
                } else {
                    pt_uv.y
                };
                let mut param_tol = crate::surface::surface::p1::map_to_2d_dir(
                    k, zone_tol, pt_uv, dir_uv, &surface,
                )?;
                // Sanity check: limit tiny derivative's huge tolerances
                let tol_lim = param_domain.length() / 100.0;
                if param_tol < tol_lim {
                    param_tol = tol_lim;
                }
                if param_domain.contains_value(param, -param_tol) {
                    found_patch = true;
                    if let Some(w) = which_sub_patch.get_mut(ii) {
                        *w = kk;
                    }
                    break;
                }
            }
            if found_patch {
                break;
            }
        }
        loop_start += num_loop_curves;
    }

    // For each sub-patch: collect its loops, find its outer loop groups and make a face
    // per group.
    let mut surface_uses: Vec<usize> = vec![0; num_sub_patches];
    let mut points_of =
        loop_points_by_piece(k, &sub_patches, &which_sub_patch, &loop_points, zone_tol)?;
    for (ii, sub_patch) in sub_patches.iter().enumerate() {
        // this piece's vertex loop points
        let piece_points = points_of
            .get_mut(ii)
            .map(std::mem::take)
            .unwrap_or_default();
        let mut patch_loops = CurveLoops::new();
        for (jj, &w) in which_sub_patch.iter().enumerate() {
            if w == ii {
                patch_loops.append_loop(&loops, jj)?;
            }
        }
        if patch_loops.loop_counts.is_empty() {
            continue;
        }

        // FindOuterLoops() needs a surface normal.
        let mut norm = Vec3::new(0.0, 0.0, 1.0);
        if curve_dim == 3 {
            let dom = sub_patch.natural_uv_domain_with_nurb(k)?;
            match ignored(sub_patch.evaluate_normal(k, dom.mid(), Side::Right, Side::Right))? {
                Some(nv) => norm = nv,
                None => continue,
            }
        }

        let mut ordered: Vec<usize> = patch_loops.curves.iter().map(|c| c.0).collect();
        let outer_loop_counts = find_outer_loops(
            k,
            &store,
            &mut ordered,
            &mut patch_loops.loop_counts,
            &mut patch_loops.orients,
            &mut norm,
            zone_tol,
        )?;
        let points_by_group = loop_points_by_group(
            k,
            &store,
            &ordered,
            &patch_loops,
            &outer_loop_counts,
            piece_points,
            norm,
            curve_dim == 2,
            zone_tol,
        )?;
        patch_loops.curves = ordered.into_iter().map(CurveKey).collect();

        // Create a Face for each outer loop group.
        let mut group = CurveLoops::new();
        let mut group_start = 0usize;
        for (&num_in_group, loop_points) in outer_loop_counts.iter().zip(points_by_group) {
            group.reset();
            for kk in 0..num_in_group {
                group.append_loop(&patch_loops, group_start + kk)?;
            }
            group_start += num_in_group;

            // (upstream counts with the patch's loop counts: module docs)
            let mut single_loops: Vec<usize> = Vec::new();
            let mut single_curves: Vec<Curve> = Vec::new();
            let mut single_orients: Vec<OrientType> = Vec::new();
            let mut ls = 0usize;
            for ll in 0..num_in_group {
                let num_loop_curves = *at(&patch_loops.loop_counts, ll)?;
                single_loops.push(num_loop_curves);
                for mm in ls..ls + num_loop_curves {
                    let key = *at(&group.curves, mm)?;
                    single_curves.push(
                        store
                            .get(key.0)
                            .ok_or_else(|| invalid("curve store"))?
                            .clone(),
                    );
                    single_orients.push(*at(&group.orients, mm)?);
                }
                ls += num_loop_curves;
            }

            // copy sub patches that have already been used
            let src_to_use = sub_patch.clone();
            let sub_domain = src_to_use.natural_uv_domain_with_nurb(k)?;
            let face_input = FaceCurvesInput {
                loops: single_loops,
                curves_3d: (curve_dim == 3)
                    .then(|| single_curves.iter().cloned().map(Some).collect()),
                uv_curves: (curve_dim == 2).then_some(single_curves),
                orientations: single_orients,
                loop_points: loop_points.clone(),
            };
            // A piece split in U keeps any V crease (#31814): it is split again, in V, so
            // that each face lies on a piece with no crease, as a surface creased in V
            // alone is. (Upstream makes a face on the piece as it is.)
            let (piece_u, piece_v) =
                match src_to_use.find_knots_by_max_continuity(k, ContinuityType::C0, false) {
                    Ok(knots) => knots,
                    Err(e) if e.is_unported_or_cancelled() => return Err(e),
                    // (unread, the piece is made a face as it is)
                    Err(_) => (Vec::new(), Vec::new()),
                };
            let r = if piece_u.is_empty() && piece_v.is_empty() {
                p7::make_face_with_curves(
                    k,
                    b,
                    region,
                    face_input,
                    src_to_use,
                    &sub_domain,
                    orientation,
                    None,
                    fenv.this_face,
                    fenv.env,
                )
                .map(|made| NewFaces {
                    region: made.region,
                    shell: made.shell,
                    faces: made.face.into_iter().collect(),
                    ..NewFaces::default()
                })
            } else {
                // The piece's loops run their curves forwards, as a caller's do: the crease
                // segments the split put in run reversed on one side, and the second split's
                // loop curve split and its crossing test read a curve's own direction as the
                // loop's (a reversed one gets its halves and neighbours the wrong way round).
                let mut face_input = face_input;
                forwards(k, &mut face_input)?;
                make_faces_with_curves(
                    k,
                    b,
                    region,
                    face_input,
                    src_to_use,
                    &sub_domain,
                    orientation,
                    fenv,
                )
            };
            match r {
                Ok(made) => {
                    if !made.faces.is_empty() {
                        if made.region.is_some() {
                            out.region = made.region;
                        }
                        if made.shell.is_some() {
                            out.shell = made.shell;
                        }
                        if let Some(u) = surface_uses.get_mut(ii) {
                            *u += made.faces.len();
                        }
                        out.faces.extend(made.faces);
                    }
                }
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                // a face that was to hold a vertex loop's point is not left out, which would
                // lose the point with no word of it (#31818)
                Err(e) if !loop_points.is_empty() => return Err(e),
                Err(_) => {}
            }
        }
    }
    let _ = surface_uses; // (unused sub-patches are dropped)
    Ok(out)
}

/// A vertex loop's point and its parameters on the piece of the surface it lies on.
#[derive(Debug, Clone, Copy)]
struct LoopPoint {
    at: Point3,
    uv: Point2,
}

/// (not upstream, solidcraft#31818) The vertex loop points `points` of a creased surface split
/// into `pieces`, each given to the first piece it lies on (dropped onto it within `zone_tol`)
/// among those a loop was assigned to (`which_piece`, a loop's piece by index), so it becomes
/// a vertex loop of a face on that piece. Upstream gives them all to the first face made,
/// whichever piece they lie on, and a point on a later piece becomes a vertex loop of a face
/// whose surface does not reach it. A point on the crease lies on both pieces and goes to the
/// first.
///
/// # Errors
///
/// [`TopologyFailure::LoopPointOffSurface`] for a point on none of those pieces; those of
/// the pieces' domains and of the drops.
fn loop_points_by_piece(
    k: &Kernel,
    pieces: &[Surface],
    which_piece: &[usize],
    points: &[Point3],
    zone_tol: f64,
) -> Result<Vec<Vec<LoopPoint>>> {
    let mut by_piece: Vec<Vec<LoopPoint>> = vec![Vec::new(); pieces.len()];
    for &p in points {
        let mut nearest = f64::INFINITY;
        let mut on = None;
        for (ii, piece) in pieces.iter().enumerate() {
            // a piece no loop was given makes no face to hold the point
            if !which_piece.contains(&ii) {
                continue;
            }
            let domain = piece.natural_uv_domain_with_nurb(k)?;
            let dropped =
                piece.drop_point::<NoObject>(k, p, &domain, &DropPointOptions::default())?;
            if dropped.gap <= zone_tol {
                on = Some((ii, dropped.result_uv));
                break;
            }
            nearest = nearest.min(dropped.gap);
        }
        let Some((held, uv)) = on.and_then(|(ii, uv)| Some((by_piece.get_mut(ii)?, uv))) else {
            return Err(failure(TopologyFailure::LoopPointOffSurface {
                at: [p.x, p.y, p.z],
                gap: nearest,
            }));
        };
        held.push(LoopPoint { at: p, uv });
    }
    Ok(by_piece)
}

/// (not upstream, solidcraft#31818) The vertex loop points `points` of one piece, each given
/// to the group whose outer loop it lies in ([`loop_polygon_about`] the point). `curves` and
/// `loops` are [`find_outer_loops`]'s output, `group_counts` the loops in each group, `norm`
/// the plane's normal and `in_uv` whether the curves are parameter curves. With one group,
/// and for a point in no outer loop, the first group takes it, as upstream's first face does.
///
/// # Errors
///
/// Those of the polygons and the containment tests.
#[allow(clippy::too_many_arguments)]
fn loop_points_by_group(
    k: &Kernel,
    store: &[Curve],
    curves: &[usize],
    loops: &CurveLoops,
    group_counts: &[usize],
    points: Vec<LoopPoint>,
    norm: Vec3,
    in_uv: bool,
    tol: f64,
) -> Result<Vec<Vec<Point3>>> {
    let mut by_group: Vec<Vec<Point3>> = vec![Vec::new(); group_counts.len()];
    if points.is_empty() {
        return Ok(by_group);
    }
    if group_counts.len() < 2 {
        if let Some(first) = by_group.first_mut() {
            first.extend(points.iter().map(|p| p.at));
        }
        return Ok(by_group);
    }
    // each group's outer loop, the first of its loops
    let mut outer_loops: Vec<std::ops::Range<usize>> = Vec::new();
    let mut counts = loops.loop_counts.iter();
    let mut start = 0usize;
    for &n in group_counts {
        let outer = start;
        let mut outer_end = start;
        for (ll, &count) in counts.by_ref().take(n).enumerate() {
            start += count;
            if ll == 0 {
                outer_end = start;
            }
        }
        outer_loops.push(outer..outer_end);
    }
    for p in points {
        let at = if in_uv {
            Point3::new(p.uv.x, p.uv.y, 0.0)
        } else {
            p.at
        };
        let mut holder = 0usize;
        for (ii, outer) in outer_loops.iter().enumerate() {
            // the loop seen along the normal, in the plane through the point: a curved
            // piece's point may stand outside its loop's box
            let flat = loop_polygon_about(
                k,
                store,
                curves,
                &loops.orients,
                outer.clone(),
                (at, norm),
                in_uv,
                tol,
            )?
            .into_iter()
            .map(|q| q - norm * (q - at).dot(norm))
            .collect();
            let mut polygon = PointSequence::new(flat, tol, true, Some(&mut norm.clone()));
            if polygon.point_containment(at)? != PointContainment::Outside {
                holder = ii;
                break;
            }
        }
        if let Some(held) = by_group.get_mut(holder) {
            held.push(p.at);
        }
    }
    Ok(by_group)
}

/// (not upstream, solidcraft#31818) The closed polygon of a loop (as [`loop_polygon`] takes
/// it) that stands on the same side of the point `at`, seen along `norm`, as the loop itself:
/// a chord stands for a piece of a curve only where the box of the piece's hull does not hold
/// the point, so curve and chord pass it alike. A piece whose box holds it is halved, until
/// the box is within `tol`: the point is on the loop then, as its polygon finds. (The chords
/// of [`loop_polygon`] turn by up to 15 degrees; a point between one and its arc was taken to
/// be on the other side of the loop.) A curve whose hull is not certain keeps those chords.
///
/// # Errors
///
/// Those of [`loop_polygon`] and of a parameter curve's copy.
#[allow(clippy::too_many_arguments)]
fn loop_polygon_about(
    k: &Kernel,
    store: &[Curve],
    curves: &[usize],
    orients: &[OrientType],
    span: std::ops::Range<usize>,
    (at, norm): (Point3, Vec3),
    in_uv: bool,
    tol: f64,
) -> Result<Vec<Point3>> {
    // two directions across the normal
    let across = if norm.x.abs() < 0.5 { Vec3::X } else { Vec3::Y };
    let e1 = norm.cross(across).unitize_or_z();
    let e2 = norm.cross(e1).unitize_or_z();
    let mut polygon = Vec::new();
    for jj in span {
        let curve = store
            .get(*self::at(curves, jj)?)
            .ok_or_else(|| invalid("curve store"))?;
        let copy = if in_uv {
            // (a 2D curve has no hull points)
            p1::uv_copy_3d(curve)?
        } else {
            Some(curve.clone())
        };
        let Some(mut points) = copy.and_then(|c| chords_about(&c, at, [e1, e2], tol)) else {
            polygon.extend(loop_polygon(k, store, curves, orients, jj..jj + 1)?);
            continue;
        };
        if *self::at(orients, jj)? == OrientType::Opposite {
            points.reverse();
        }
        polygon.extend(points);
    }
    Ok(polygon)
}

/// The ends of the chords of [`loop_polygon_about`] for one 3D curve, along its parameter;
/// `axes` are two unit vectors across the direction the point is seen along. `None` where a
/// piece's hull is not certain.
fn chords_about(curve: &Curve, at: Point3, axes: [Vec3; 2], tol: f64) -> Option<Vec<Point3>> {
    let whole = curve.natural_interval();
    let mut ends = Vec::new();
    // the pieces still to read, the next one last
    let mut pending = vec![(whole.min(), whole.max())];
    while let Some((p, q)) = pending.pop() {
        let hull = curve.piece_hull_points(&Extent1d::from_min_max(p, q))?;
        let mut holds = true;
        let mut size = 0.0_f64;
        for axis in axes {
            let (mut lo, mut hi) = (f64::INFINITY, f64::NEG_INFINITY);
            for &(point, error) in &hull {
                let x = (point - at).dot(axis);
                // (a unit axis takes at most sqrt 3 times the error of each coordinate)
                lo = lo.min(x - 2.0 * error);
                hi = hi.max(x + 2.0 * error);
            }
            if !(lo.is_finite() && hi.is_finite()) {
                return None;
            }
            holds &= lo <= 0.0 && hi >= 0.0;
            size = size.max(hi - lo);
        }
        let m = 0.5 * (p + q);
        // (a box of sides `tol / 2` round the point has its piece's ends within `tol` of it)
        if holds && size > 0.5 * tol && p < m && m < q {
            pending.push((m, q));
            pending.push((p, m));
            continue;
        }
        if ends.is_empty() {
            ends.push(hull.first()?.0);
        }
        ends.push(hull.last()?.0);
    }
    Some(ends)
}

/// Each curve of `input` its loop runs reversed ([`OrientType::Opposite`]) turned into a
/// reversed copy run forwards ([`OrientType::Same`]): the same loops, every curve running
/// the loop's way. A curve that can't be reversed (an iso or composite curve) is kept as it
/// is (#31814).
fn forwards(k: &Kernel, input: &mut FaceCurvesInput) -> Result<()> {
    let curves: Vec<Option<&mut Curve>> = match (input.uv_curves.as_mut(), input.curves_3d.as_mut())
    {
        (Some(uv), _) => uv.iter_mut().map(Some).collect(),
        (None, Some(c3)) => c3.iter_mut().map(Option::as_mut).collect(),
        (None, None) => return Ok(()),
    };
    for (curve, orient) in curves.into_iter().zip(input.orientations.iter_mut()) {
        let Some(curve) = curve.filter(|_| *orient == OrientType::Opposite) else {
            continue;
        };
        let mut reversed = curve.clone();
        let interval = reversed.natural_interval();
        match reversed.reverse_parameterization(k, &interval) {
            Ok(_) => {
                *curve = reversed;
                *orient = OrientType::Same;
            }
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => {}
        }
    }
    Ok(())
}

/// `SmTol::MapTo1d(tol, param, curve)`: `tol` over the curve's first derivative at
/// `param` (its `Evaluate` status ignored: a zero derivative then).
fn map_curve_tol_to_1d(k: &Kernel, curve: &Curve, tol_3d: f64, param: f64) -> Result<f64> {
    let deriv = ignored(curve.evaluate(k, param, 1, true, true))?
        .and_then(|d| d.get(1).copied())
        .unwrap_or(Vec3::new(0.0, 0.0, 0.0));
    Ok(tol::map_to_1d(tol_3d, deriv, &curve.natural_interval()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::{SM_ERR, SM_ERR_NULL_POINTER};
    use crate::geom::attribute::AttributeStore;
    use crate::math::det;
    use crate::math::Point2;
    use crate::nurbs::b_spline_curve::BSplineCurve;
    use crate::surface::plane::Plane;

    fn code(e: &SolidError) -> Option<i32> {
        e.upstream_status()
    }

    /// Runs `f` on a new B-rep (`new SmBrep()`) with an arena-only notification store.
    fn with_brep<R>(
        f: impl FnOnce(&mut Kernel, &mut Brep, &mut FaceBuildEnv<'_, '_>) -> R,
    ) -> (R, Brep) {
        let mut k = Kernel::default();
        let mut b = p3::new_brep(&mut k, tol::USE_DEFAULT, tol::USE_DEFAULT).unwrap();
        let mut records = crate::topology::topology::NotifyRecords::new();
        let mut attributes = AttributeStore::default();
        let mut env = NotifyEnv {
            records: &mut records,
            attributes: &mut attributes,
            context: None,
            key_of: &loopuse::notify_ref,
        };
        let mut marks = Marks::default();
        let this_face = |f: FaceId| loopuse::notify_ref(EntityRef::Face(f));
        let mut fenv = FaceBuildEnv {
            env: &mut env,
            marks: &mut marks,
            this_face: &this_face,
        };
        let r = f(&mut k, &mut b, &mut fenv);
        (r, b)
    }

    fn plane() -> Surface {
        Surface::from(Plane::from_normal(
            Point3::new(0.0, 0.0, 0.0),
            Vec3::new(0.0, 0.0, 1.0),
        ))
    }

    fn unit_box() -> Extent2d {
        Extent2d::from_points(Point2::new(0.0, 0.0), Point2::new(1.0, 1.0))
    }

    fn line(a: [f64; 3], b: [f64; 3]) -> Curve {
        Curve::from(
            Line::create_line_segment(
                3,
                Point3::new(a[0], a[1], a[2]),
                Point3::new(b[0], b[1], b[2]),
                None,
            )
            .unwrap(),
        )
    }

    #[test]
    fn horn_faces_keep_the_internal_pole_on_the_boundary() {
        use crate::geom::axis2_placement::Axis2Placement;
        use crate::nurbs::b_spline_curve::NurbCircleParam;
        use crate::surface::procedural_sweep::ProceduralSweep;

        with_brep(|k, b, fenv| {
            let circle = |frame: Axis2Placement, start, end| {
                BSplineCurve::create_circle_segment(
                    3,
                    &frame,
                    2.0,
                    start,
                    end,
                    NurbCircleParam::Quadratic,
                )
                .unwrap()
            };
            let profile = circle(
                Axis2Placement::new(Vec3::ZERO, Vec3::Y, Vec3::Z),
                -270.0,
                90.0,
            );
            let path = circle(Axis2Placement::IDENTITY, -90.0, 0.0);
            let (definition, net) =
                ProceduralSweep::create_path_exact(&profile, &path, Vec3::Z).unwrap();
            let domain = net.natural_uv_domain();
            let mut surface = Surface::from(net);
            surface.set_sweep_definition(definition);
            let faces =
                create_faces_from_surface(k, b, Some(surface), &domain, ContinuityType::G1, fenv)
                    .unwrap();
            assert_eq!(faces.len(), 2);
            let mut area = 0.0;
            for face in faces {
                let wall = face2::surface(b, face).unwrap().unwrap();
                assert!(wall
                    .assert_valid(k, None, 0, crate::geom::assert_array::ObjectKey(0))
                    .unwrap());
                area += crate::mass::integrator::properties::face_area(k, b, face, 1e-6).unwrap();
            }
            let expected = 4.0 * det::powi(std::f64::consts::PI, 2);
            eprintln!("horn quarter area {area}, expected {expected}");
            assert!((area - expected).abs() < 1e-3, "{area}");
        });
    }

    /// A face made on a surface's parameter rectangle keeps the rectangle's natural
    /// iso-line pcurves as its edge uses' trims (WR-722): every side carries one, and it
    /// runs from one corner of the rectangle to the next along that side. Upstream drops
    /// them and leaves each trim to a later projection of the edge's curve, a fit.
    #[test]
    fn a_face_on_a_parameter_rectangle_keeps_its_iso_line_trims() {
        let (made, b) = with_brep(|k, b, fenv| {
            create_face_in_region_from_surface(k, b, None, Some(plane()), &unit_box(), fenv)
        });
        let face = made.unwrap().face;
        let k = Kernel::default();
        let edges = crate::topology::topology_traverser::face_edges(&b, face).unwrap();
        assert_eq!(edges.len(), 4);
        let corner = |p: Point3| {
            let on = |x: f64| x.abs() <= 1e-12 || (x - 1.0).abs() <= 1e-12;
            on(p.x) && on(p.y)
        };
        let mut sides = Vec::new();
        for e in edges {
            let mut trims = 0;
            for eu in crate::topology::edge::edgeuses(&b, e, None, None).unwrap() {
                let Some(trim) =
                    crate::topology::edgeuse::p1::uv_trim_curve_pointer(&b, eu).unwrap()
                else {
                    continue;
                };
                let t = trim.natural_interval();
                let s = trim.evaluate_point(&k, t.min()).unwrap();
                let f = trim.evaluate_point(&k, t.max()).unwrap();
                assert!(corner(s) && corner(f), "trim {s:?} -> {f:?}");
                // one side of the rectangle: the ends differ in exactly one parameter
                let du = (f.x - s.x).abs();
                let dv = (f.y - s.y).abs();
                assert!((du - 1.0).abs() + dv <= 1e-12 || du + (dv - 1.0).abs() <= 1e-12);
                sides.push(((s.x + f.x) / 2.0, (s.y + f.y) / 2.0));
                trims += 1;
            }
            assert!(trims >= 1, "edge {e:?} has no UV trim");
        }
        // the four sides, each once
        sides.sort_by(|a, b| a.partial_cmp(b).unwrap());
        sides.dedup_by(|a, b| (a.0 - b.0).abs() <= 1e-12 && (a.1 - b.1).abs() <= 1e-12);
        assert_eq!(sides.len(), 4, "{sides:?}");
    }

    /// The natural sides of a face on `surface` over `domain`: each is stored as its UV
    /// line's degree-one spline, parameterised on its edge's interval, and lifts onto the
    /// edge's curve within `lift`. Returns how many sides hold such a trim.
    fn degree_one_spline_sides(surface: &Surface, domain: &Extent2d, lift: f64) -> usize {
        let (made, b) = with_brep(|k, b, fenv| {
            create_face_in_region_from_surface(k, b, None, Some(surface.clone()), domain, fenv)
        });
        let face = made.unwrap().face;
        let k = Kernel::default();
        let mut sides = 0;
        for e in crate::topology::topology_traverser::face_edges(&b, face).unwrap() {
            let curve = crate::topology::edge::curve(&b, e).unwrap().unwrap();
            let span = curve.natural_interval();
            let mut trims = 0;
            for eu in crate::topology::edge::edgeuses(&b, e, None, None).unwrap() {
                let Some(trim) =
                    crate::topology::edgeuse::p1::uv_trim_curve_pointer(&b, eu).unwrap()
                else {
                    continue;
                };
                assert!(
                    matches!(trim.kind(), crate::curve::curve::CurveKind::BSpline(_)),
                    "edge {e:?}: {:?}",
                    trim.kind()
                );
                assert_eq!(trim.degree().unwrap(), 1);
                let t = trim.natural_interval();
                assert_eq!((t.min(), t.max()), (span.min(), span.max()));
                for s in [0.25, 0.5, 0.75] {
                    let at = span.min() + s * (span.max() - span.min());
                    let uv = trim.evaluate_point(&k, at).unwrap();
                    let on_net = surface.evaluate_point(&k, Point2::new(uv.x, uv.y)).unwrap();
                    let on_edge = curve.evaluate_point(&k, at).unwrap();
                    assert!(
                        (on_net - on_edge).length() <= lift,
                        "edge {e:?}: {on_net:?} {on_edge:?}"
                    );
                }
                trims += 1;
            }
            assert!(trims >= 1, "edge {e:?} has no UV trim");
            sides += trims;
        }
        sides
    }

    /// On a B-spline surface each natural side is stored as the line's degree-one spline,
    /// parameterised on its edge's interval, so the trim lifts onto the edge curve
    /// (the net's own form, which stitching and corner edits bound directly).
    #[test]
    fn a_spline_face_keeps_its_natural_sides_as_degree_one_splines_on_the_edge_interval() {
        // a twisted bilinear patch: not a plane, every iso line straight
        let net = crate::nurbs::b_spline_surface::BSplineSurface::create_bilinear_surface(
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(1.0, 0.0, 0.0),
            Point3::new(0.0, 1.0, 0.0),
            Point3::new(1.0, 1.0, 0.5),
        )
        .unwrap();
        assert_eq!(
            degree_one_spline_sides(&Surface::from(net), &unit_box(), 1e-12),
            4
        );
    }

    /// So is each natural side of a face on a full cylinder, an analytic surface that is
    /// not a plane: the two circles and the seam, once on each side of the period. A UV
    /// line there has no bound on its trim's distance (`TrimPair::of` takes only an
    /// exactly evaluated trim), its degree-one spline has. On a plane the line stays.
    #[test]
    fn a_cylinder_face_keeps_its_natural_sides_as_degree_one_splines_and_a_plane_its_lines() {
        let mut cylinder = crate::surface::cone::Cone::new_cylinder_bounded(
            Point3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            2.0,
            0.0,
            360.0,
            3.0,
            false,
            false,
            false,
        );
        cylinder.make_nurb(&Kernel::default()).unwrap();
        let surface = Surface::from(cylinder);
        let domain = surface
            .natural_uv_domain_with_nurb(&Kernel::default())
            .unwrap();
        // (the seam's edge is used twice, once on each side of the period)
        assert_eq!(degree_one_spline_sides(&surface, &domain, 1e-12), 4);

        let (made, b) = with_brep(|k, b, fenv| {
            create_face_in_region_from_surface(k, b, None, Some(plane()), &unit_box(), fenv)
        });
        let face = made.unwrap().face;
        let mut lines = 0;
        for e in crate::topology::topology_traverser::face_edges(&b, face).unwrap() {
            for eu in crate::topology::edge::edgeuses(&b, e, None, None).unwrap() {
                if let Some(trim) =
                    crate::topology::edgeuse::p1::uv_trim_curve_pointer(&b, eu).unwrap()
                {
                    assert!(
                        matches!(trim.kind(), crate::curve::curve::CurveKind::Line(_)),
                        "edge {e:?}: {:?}",
                        trim.kind()
                    );
                    lines += 1;
                }
            }
        }
        assert_eq!(lines, 4);
    }

    /// The trims of a face made on `surface` over `domain` are the rectangle's four sides
    /// (without the two at the ends of `v` or `u` where these are `poles`: a pole's side is a
    /// point and makes no edge), each once and none projected: a degree-one spline between two corners of `domain`, bit
    /// for bit (a pcurve stays inside its surface's domain), proved within its edge's
    /// tolerance of the edge's curve over the whole interval.
    fn keeps_its_sides_proved(
        name: &str,
        surface: &Surface,
        domain: &Extent2d,
        poles: Option<SurfParamType>,
    ) {
        let (made, b) = with_brep(|k, b, fenv| {
            create_face_in_region_from_surface(k, b, None, Some(surface.clone()), domain, fenv)
        });
        let face = made.unwrap().face;
        let k = Kernel::default();
        let (lo, hi) = (domain.min(), domain.max());
        let mut sides = Vec::new();
        for e in crate::topology::topology_traverser::face_edges(&b, face).unwrap() {
            let tolerance = b.edge(e).unwrap().tolerance;
            for eu in crate::topology::edge::edgeuses(&b, e, None, None).unwrap() {
                let Some(trim) = b.edgeuse(eu).unwrap().uv_trim_curve.as_ref() else {
                    continue;
                };
                let crate::curve::curve::CurveKind::BSpline(spline) = trim.kind() else {
                    panic!("{name}: {:?}", trim.kind());
                };
                let cpts = spline.gw_nurb().unwrap().cpts();
                assert_eq!(cpts.len(), 2, "{name}");
                // (each end as its corner: on the high side in u, in v)
                let mut ends: Vec<(bool, bool)> = cpts
                    .iter()
                    .map(|p| {
                        assert!(p.x == lo.x || p.x == hi.x, "{name}: u {:e}", p.x);
                        assert!(p.y == lo.y || p.y == hi.y, "{name}: v {:e}", p.y);
                        (p.x == hi.x, p.y == hi.y)
                    })
                    .collect();
                ends.sort_unstable();
                sides.push(ends);
                let bound = crate::topology::edgeuse::p3::raised_trim_bound(
                    &k, &b, eu, trim, tolerance, true,
                )
                .unwrap();
                assert!(
                    bound.is_some_and(|bound| bound <= tolerance),
                    "{name}: {bound:?} against {tolerance:e}"
                );
            }
        }
        sides.sort_unstable();
        let (l, h) = (false, true);
        let mut want = Vec::new();
        if poles != Some(SurfParamType::U) {
            want.extend([[(l, l), (l, h)], [(h, l), (h, h)]]);
        }
        if poles != Some(SurfParamType::V) {
            want.extend([[(l, l), (h, l)], [(l, h), (h, h)]]);
        }
        want.sort_unstable();
        assert_eq!(sides, want, "{name}");
    }

    /// A cylinder, a cone, a sphere and a torus keep their natural sides with a proof over the
    /// whole interval, the seam once on each side of the period.
    #[test]
    fn natural_sides_are_kept_and_proved_over_their_whole_edges() {
        use crate::surface::cone::Cone;
        use crate::surface::sphere::{Sphere, SphereOptions};
        use crate::surface::torus::{Torus, TorusOptions};

        let k = Kernel::default();
        let origin = Point3::new(3.0, -2.0, 1.0);
        let x = Vec3::new(1.0 / 3.0, 2.0 / 3.0, -2.0 / 3.0);
        let y = Vec3::new(2.0 / 3.0, 1.0 / 3.0, 2.0 / 3.0);
        let degrees = |v0, v1| Extent2d::from_points(Point2::new(0.0, v0), Point2::new(360.0, v1));
        let mut surfaces: Vec<(String, Surface, Option<SurfParamType>)> = Vec::new();
        for swap in [false, true] {
            for (name, top) in [("cylinder", 2.0), ("cone", 0.5)] {
                let mut cone =
                    Cone::new_bounded(origin, x, y, 2.0, top, 0.0, 360.0, 3.0, swap, false, false);
                cone.make_nurb(&k).unwrap();
                surfaces.push((format!("{name}, swapped {swap}"), Surface::from(cone), None));
            }
            let sphere = Sphere::new(
                &k,
                origin,
                x,
                y,
                degrees(-90.0, 90.0),
                2.0,
                SphereOptions {
                    swap_uv: swap,
                    ..SphereOptions::default()
                },
            )
            .unwrap();
            let poles = if swap {
                SurfParamType::U
            } else {
                SurfParamType::V
            };
            surfaces.push((
                format!("sphere, swapped {swap}"),
                Surface::from(sphere),
                Some(poles),
            ));
            let torus = Torus::new(
                &k,
                origin,
                x,
                y,
                degrees(0.0, 360.0),
                5.0,
                1.0,
                TorusOptions {
                    swap_uv: swap,
                    ..TorusOptions::default()
                },
            )
            .unwrap();
            surfaces.push((format!("torus, swapped {swap}"), Surface::from(torus), None));
        }
        for (name, surface, poles) in &surfaces {
            let domain = surface.natural_uv_domain_with_nurb(&k).unwrap();
            keeps_its_sides_proved(name, surface, &domain, *poles);
        }
    }

    /// A side's end is the domain's own corner. The UV line stores a point and a vector, and
    /// `-1 + (0.1 - -1)` rounds to 0.10000000000000009, past the surface.
    #[test]
    fn a_natural_side_ends_on_the_domain_corner() {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::math::{CPoint, NOW};
        use crate::nurbs::srf_basic::Surface as Net;

        let knots = || vec![-1.0, -1.0, 0.1, 0.1];
        let at = |x, y, z| CPoint::new(x, y, z, NOW);
        let twisted = vec![
            vec![at(0.0, 0.0, 0.0), at(0.0, 1.0, 0.0)],
            vec![at(1.0, 0.0, 0.0), at(1.0, 1.0, 0.5)],
        ];
        let net = Net::new(twisted, 1, 1, knots(), knots()).unwrap();
        let surface = Surface::from(BSplineSurface::from_nurb(net, false));
        let domain = Extent2d::from_points(Point2::new(-1.0, -1.0), Point2::new(0.1, 0.1));
        keeps_its_sides_proved("a net to 0.1", &surface, &domain, None);
    }

    /// The iso curves of an offset surface are fits with a parameter of their own, so the UV
    /// sides are not exact trims of these edges: none is kept over an edge that does not cover
    /// it. The samples can only show that a trim is off its edge.
    #[test]
    fn a_side_whose_curve_is_a_fit_keeps_no_trim_its_edge_does_not_cover() {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::math::{CPoint, NOW};
        use crate::nurbs::srf_basic::Surface as Net;
        use crate::surface::offset_surface::{OffsetSurface, SS_UNKNOWN};

        let knots = || vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        let row = |x: f64, lift: f64| {
            vec![
                CPoint::new(x, 0.0, lift, NOW),
                CPoint::new(x, 1.0, 3.0 + lift, NOW),
                CPoint::new(x, 4.0, lift, NOW),
            ]
        };
        let net = Net::new(
            vec![row(0.0, 0.0), row(1.0, 2.0), row(4.0, 0.0)],
            2,
            2,
            knots(),
            knots(),
        )
        .unwrap();
        let base = Surface::from(BSplineSurface::from_nurb(net, false));
        let k = Kernel::default();
        let surface = Surface::from(OffsetSurface::new(&k, 0.25, base, true, SS_UNKNOWN).unwrap());
        let (made, b) = with_brep(|k, b, fenv| {
            create_face_in_region_from_surface(k, b, None, Some(surface.clone()), &unit_box(), fenv)
        });
        let face = made.unwrap().face;
        let edges = crate::topology::topology_traverser::face_edges(&b, face).unwrap();
        assert_eq!(edges.len(), 4);
        for e in edges {
            let edge = b.edge(e).unwrap();
            let curve = edge.curve.as_ref().unwrap();
            for &eu in &edge.edgeuses {
                let Some(trim) = b.edgeuse(eu).unwrap().uv_trim_curve.as_ref() else {
                    continue;
                };
                for i in 0..=16 {
                    let t = edge.interval.evaluate(f64::from(i) / 16.0);
                    let uv = trim.evaluate_point(&k, t).unwrap();
                    let on_face = surface.evaluate_point(&k, Point2::new(uv.x, uv.y)).unwrap();
                    let off = on_face.distance(curve.evaluate_point(&k, t).unwrap());
                    assert!(
                        off <= edge.tolerance,
                        "edge {e:?} at {t}: {off:e} against {:e}",
                        edge.tolerance
                    );
                }
            }
        }
    }

    /// A natural side lies on the net its curve is read off, so keeping it raises no edge,
    /// however far the net may be from the definition it is kept for. An edge raised to that
    /// bound before its face is stitched pairs with whatever is that near: a screw's thin
    /// core (`screw_sweep::a_section_with_an_edge_on_the_axis_builds_its_coil`, radius 5e-4,
    /// walls built to 8e-4) came out open.
    #[test]
    fn a_natural_side_on_a_definitions_net_leaves_its_edge_as_it_is() {
        for bound in [1e-9, 1e-4] {
            let (k, mut blend) = crate::surface::extend::test_support::round_blend(1, true);
            blend.def.bound = bound;
            let surface = Surface::from(blend);
            let domain = surface.natural_uv_domain_with_nurb(&k).unwrap();
            let (made, b) = with_brep(|k, b, fenv| {
                create_face_in_region_from_surface(k, b, None, Some(surface.clone()), &domain, fenv)
            });
            let face = made.unwrap().face;
            let edges = crate::topology::topology_traverser::face_edges(&b, face).unwrap();
            assert_eq!(edges.len(), 4);
            for e in edges {
                let edge = b.edge(e).unwrap();
                assert_eq!(edge.tolerance, b.tolerance(), "{bound:e}");
                let curve = edge.curve.as_ref().unwrap();
                let mut trims = 0;
                for &eu in &edge.edgeuses {
                    let Some(trim) = b.edgeuse(eu).unwrap().uv_trim_curve.as_ref() else {
                        continue;
                    };
                    trims += 1;
                    for i in 0..=16 {
                        let t = edge.interval.evaluate(f64::from(i) / 16.0);
                        let uv = trim.evaluate_point(&k, t).unwrap();
                        let on_net = surface.evaluate_point(&k, Point2::new(uv.x, uv.y)).unwrap();
                        let off = on_net.distance(curve.evaluate_point(&k, t).unwrap());
                        assert!(off <= 1e-12, "{bound:e}, edge {e:?} at {t}: {off:e}");
                    }
                }
                assert_eq!(trims, 1, "{bound:e}");
            }
        }
    }

    /// A blend whose definition has no section where a side runs (here nowhere on its toy net)
    /// still gives a face, on edges without trims: a side that does not lift is not kept.
    #[test]
    fn a_blend_whose_sides_do_not_lift_still_gives_a_face() {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::surface::procedural_blend::{BlendDefinitionInput, ProceduralBlend};

        let k = Kernel::default();
        let square = |z: f64| {
            BSplineSurface::create_bilinear_surface(
                Point3::new(0.0, 0.0, z),
                Point3::new(10.0, 0.0, z),
                Point3::new(0.0, 10.0, z),
                Point3::new(10.0, 10.0, z),
            )
            .unwrap()
        };
        let line = BSplineCurve::create_line_segment(
            3,
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(1.0, 0.0, 0.0),
        )
        .unwrap();
        let (s0, s1) = (Surface::from(square(0.0)), Surface::from(square(1.0)));
        let input = BlendDefinitionInput {
            supports: [&s0, &s1],
            sides: [1.0, -1.0],
            offsets: [2.0, 2.0],
            law: None,
            order: 1,
            thumbweight: 0.0,
            leader: &line,
            seeds: [&line, &line],
            bound: 1e-6,
            chamfer: None,
        };
        let blend = ProceduralBlend::create(&k, &square(0.0), &input, |_, w| w < 1.0).unwrap();
        let surface = Surface::from(blend);
        let domain = surface.natural_uv_domain_with_nurb(&k).unwrap();
        let middle = domain.evaluate(0.0, 0.5);
        assert!(surface.evaluate_point(&k, middle).is_err());
        let (made, b) = with_brep(|k, b, fenv| {
            create_face_in_region_from_surface(k, b, None, Some(surface), &domain, fenv)
        });
        let face = made.unwrap().face;
        let edges = crate::topology::topology_traverser::face_edges(&b, face).unwrap();
        assert_eq!(edges.len(), 4);
        assert!(b
            .edgeuses()
            .iter()
            .all(|(_, eu)| eu.uv_trim_curve.is_none()));
    }

    #[test]
    fn null_surfaces_and_curves_are_null_pointer_statuses() {
        let (r, _) = with_brep(|k, b, fenv| {
            create_face_in_region_from_surface(k, b, None, None, &unit_box(), fenv)
        });
        let e = r.unwrap_err();
        assert_eq!(code(&e), Some(SM_ERR_NULL_POINTER));
        assert_eq!(e.topology_failure(), Some(&TopologyFailure::NoSurfaceGiven));
        let (r, _) = with_brep(|k, b, fenv| {
            create_faces_from_surface(k, b, None, &unit_box(), ContinuityType::C0, fenv)
        });
        let e = r.unwrap_err();
        assert_eq!(code(&e), Some(SM_ERR_NULL_POINTER));
        assert_eq!(e.topology_failure(), Some(&TopologyFailure::NoSurfaceGiven));
        let (r, _) = with_brep(|k, b, fenv| {
            create_faces_with_curves(k, b, None, &[4], None, &[], Some(plane()), fenv)
        });
        let e = r.unwrap_err();
        assert_eq!(code(&e), Some(SM_ERR_NULL_POINTER));
        assert_eq!(e.topology_failure(), Some(&TopologyFailure::NoCurveGiven));
    }

    #[test]
    fn domain_outside_the_natural_one_is_sm_err_and_editing_is_untouched() {
        // a bilinear patch over [0, 1]^2; [-0.5, 1] x [0, 1] is not contained
        let bs = crate::nurbs::b_spline_surface::BSplineSurface::create_bilinear_surface(
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(1.0, 0.0, 0.0),
            Point3::new(0.0, 1.0, 0.0),
            Point3::new(1.0, 1.0, 0.0),
        )
        .unwrap();
        let dom = Extent2d::from_points(Point2::new(-0.5, 0.0), Point2::new(1.0, 1.0));
        let (r, b) = with_brep(|k, b, fenv| {
            create_face_in_region_from_surface(k, b, None, Some(Surface::from(bs)), &dom, fenv)
        });
        let e = r.unwrap_err();
        assert_eq!(code(&e), Some(SM_ERR));
        assert_eq!(
            e.topology_failure(),
            Some(&TopologyFailure::UvDomainOutsideSurface)
        );
        assert!(!b.editing_enabled());
    }

    #[test]
    fn long_planar_boundary_preserves_edge_uses_and_cached_order() {
        const N: usize = 256;
        let radius = 30.0;
        let step = std::f64::consts::TAU / N as f64;
        let points: Vec<_> = (0..N)
            .map(|i| {
                let (sin, cos) = det::sin_cos(step * i as f64);
                [radius * cos, radius * sin, 0.0]
            })
            .collect();
        let curves: Vec<_> = (0..N)
            .map(|i| {
                let a = points[i];
                let z = points[(i + 1) % N];
                if i % 2 == 0 {
                    line(a, z)
                } else {
                    line(z, a)
                }
            })
            .collect();
        with_brep(|k, b, fenv| {
            let (faces, mapping) =
                create_planar_faces_with_3d_curves_and_edges(k, b, None, &curves, 1e-6, fenv)
                    .unwrap();
            assert_eq!(faces.len(), 1);
            assert_eq!(mapping.len(), N);
            assert_eq!(b.edge_list().len(), N);
            assert_eq!(b.vertex_list().len(), N);
            let face = faces[0];
            let loops = face2::loops(b, face, false, None).unwrap();
            assert_eq!(loops.len(), 1);
            assert_eq!(b.face(face).unwrap().loops, loops);
            let lp = loops[0];
            let (primary, mate) = loopuse::loop_loopuses(b, lp).unwrap();
            for lu in [primary, mate.unwrap()] {
                let uses = loopuse::edgeuses(b, lu, None, None).unwrap();
                assert_eq!(uses.len(), N);
                for eu in uses {
                    assert_eq!(
                        b.edgeuse(eu).unwrap().owner,
                        crate::topology::EdgeuseOwner::Loopuse(Some(lu))
                    );
                }
            }
            let expected_cache: Vec<_> = loopuse::loop_edgeuses(b, lp)
                .unwrap()
                .into_iter()
                .map(|eu| {
                    let record = b.edgeuse(eu).unwrap();
                    crate::topology::LoopEdge {
                        edge: record.edge.unwrap(),
                        forward: record.orientation == OrientType::Same,
                    }
                })
                .collect();
            assert_eq!(b.loop_(lp).unwrap().edges, expected_cache);
            let expected_area = 0.5 * N as f64 * radius * radius * det::sin(step);
            let area = crate::mass::integrator::properties::face_area(k, b, face, 1e-6).unwrap();
            assert!(
                (area - expected_area).abs() < 1e-5,
                "{area} != {expected_area}"
            );
        });
    }

    #[test]
    fn open_or_empty_curve_sets_make_no_plane() {
        let open = vec![
            line([0.0, 0.0, 0.0], [1.0, 0.0, 0.0]),
            line([1.0, 0.0, 0.0], [1.0, 1.0, 0.0]),
        ];
        for curves in [open, Vec::new()] {
            let (r, _) = with_brep(|k, b, fenv| {
                create_planar_face_with_3d_curves(k, b, None, &curves, 1e-6, fenv)
            });
            let e = r.unwrap_err();
            assert_eq!(code(&e), Some(SM_ERR));
            // the plane's failure is kept as the cause, and gives the class
            let cause = e.cause().expect("the plane's failure is the cause");
            assert_eq!(
                e.topology_failure(),
                Some(&TopologyFailure::NoPlaneThroughCurves {
                    class: cause.kind()
                })
            );
            assert_eq!(e.kind(), cause.kind());
            let (r, _) = with_brep(|k, b, fenv| {
                create_planar_faces_with_3d_curves(k, b, None, &curves, 1e-6, fenv)
            });
            let e = r.unwrap_err();
            assert_eq!(code(&e), Some(SM_ERR));
            let cause = e.cause().expect("the plane's failure is the cause");
            assert_eq!(
                e.topology_failure(),
                Some(&TopologyFailure::NoPlaneThroughCurves {
                    class: cause.kind()
                })
            );
            assert_eq!(e.kind(), cause.kind());
        }
    }

    /// A failure that chains a caught error takes its class from it and keeps `SM_ERR`
    /// (`docs/failure-codes-and-reproduction.md` rule 6; review of #21110): an
    /// unsupported or invalid-input error caught by the plane or the face construction is
    /// reported as unsupported or invalid input, not as `failed`.
    #[test]
    fn a_caught_error_gives_the_plane_and_face_failures_their_class() {
        let unsupported = SolidError::topology("caught", TopologyFailure::NoEdgeToAimAt);
        assert_eq!(unsupported.kind(), ErrorKind::Unsupported);
        let e = plane_failed(unsupported.clone());
        assert_eq!(
            e.topology_failure(),
            Some(&TopologyFailure::NoPlaneThroughCurves {
                class: ErrorKind::Unsupported
            })
        );
        assert_eq!(e.kind(), ErrorKind::Unsupported);
        assert_eq!(code(&e), Some(SM_ERR));
        assert_eq!(e.cause(), Some(&unsupported));

        let invalid = SolidError::topology("caught", TopologyFailure::NotASheet);
        for caught in [unsupported, invalid] {
            let e = caused(|class| TopologyFailure::FaceNotMade { class })(caught.clone());
            assert_eq!(
                e.topology_failure(),
                Some(&TopologyFailure::FaceNotMade {
                    class: caught.kind()
                })
            );
            assert_eq!(e.kind(), caught.kind(), "{caught:?}");
            assert_eq!(code(&e), Some(SM_ERR));
            assert_eq!(e.cause(), Some(&caught));
        }
    }

    /// #31814: a biquadratic patch with a `C0` crease at 0.5 in both U and V is split in both
    /// directions: a face for each piece a loop group covers, each on a piece with no crease
    /// left, and the B-rep passes the check. Split in U alone, each face kept its V crease
    /// (`Bad Surf Discontinuity`, and `Bad CurveKink` on the edges crossing it). The loops are
    /// the goldens' `topology.brep_p8` `make_faces_uv_crease_uv_*` ones: the full square and an
    /// inner one across both creases (4 faces, 2 before), and a strip left of the U crease
    /// across the V one (2 faces, 1 before). (A hole across a crease is not split in either
    /// direction: the crease segment would join two loops, and the split only parts one.)
    #[test]
    fn a_surface_creased_in_u_and_v_is_split_in_both() {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::math::{CPoint, NOW};
        use crate::nurbs::srf_basic::Surface as NlSurface;
        // degree 2, 4 spans, the middle knot doubled: a crease at 0.5
        let knots = vec![0.0, 0.0, 0.0, 0.25, 0.5, 0.5, 0.75, 1.0, 1.0, 1.0];
        let n = knots.len() - 3;
        let net: Vec<Vec<CPoint>> = (0..n)
            .map(|i| {
                (0..n)
                    .map(|j| {
                        let h = 0.1 * ((i * 7 + j * 3) % 5) as f64 - 0.2;
                        CPoint::new(i as f64 / (n - 1) as f64, j as f64 / (n - 1) as f64, h, NOW)
                    })
                    .collect()
            })
            .collect();
        let surface = || {
            let nl = NlSurface::new(net.clone(), 2, 2, knots.clone(), knots.clone()).unwrap();
            Surface::from(BSplineSurface::from_nurb(nl, false))
        };
        // A UV rectangle's four sides, counterclockwise; reversed, clockwise.
        let rect = |u0: f64, v0: f64, u1: f64, v1: f64, reversed: bool| {
            let corners = [[u0, v0], [u1, v0], [u1, v1], [u0, v1]];
            let sides: Vec<Curve> = (0..4)
                .map(|i| {
                    let (a, b) = (corners[i], corners[(i + 1) % 4]);
                    Curve::from(Line::from_points(
                        Point3::new(a[0], a[1], 0.0),
                        Point3::new(b[0], b[1], 0.0),
                        2,
                    ))
                })
                .collect();
            if reversed {
                sides.into_iter().rev().collect()
            } else {
                sides
            }
        };
        let cases = [
            ("full", vec![rect(0.0, 0.0, 1.0, 1.0, false)], 4),
            ("inner", vec![rect(0.1, 0.2, 0.9, 0.8, false)], 4),
            ("left", vec![rect(0.1, 0.1, 0.4, 0.9, false)], 2),
        ];
        for (name, loops, faces) in cases {
            let orientations = loops
                .iter()
                .enumerate()
                .flat_map(|(i, l)| {
                    vec![
                        if i == 0 {
                            OrientType::Same
                        } else {
                            OrientType::Opposite
                        };
                        l.len()
                    ]
                })
                .collect();
            let input = FaceCurvesInput {
                loops: loops.iter().map(Vec::len).collect(),
                curves_3d: None,
                uv_curves: Some(loops.into_iter().flatten().collect()),
                orientations,
                loop_points: Vec::new(),
            };
            let (made, mut b) = with_brep(|k, b, fenv| {
                make_faces_with_curves(
                    k,
                    b,
                    None,
                    input,
                    surface(),
                    &unit_box(),
                    OrientType::Same,
                    fenv,
                )
            });
            let made = made.unwrap();
            assert_eq!(
                made.faces.len(),
                faces,
                "{name}: a face per piece the loops cover"
            );
            let mut k = Kernel::default();
            for &f in &made.faces {
                let s = b.face(f).unwrap().surface.clone().unwrap();
                let (u, v) = s
                    .find_knots_by_max_continuity(&k, ContinuityType::C0, false)
                    .unwrap();
                assert!(
                    u.is_empty() && v.is_empty(),
                    "{name}: face {f:?} keeps a crease: u {u:?}, v {v:?}"
                );
            }
            let sound = crate::topology::brep::validation::soundness(&mut k, &mut b).unwrap();
            assert!(sound.check.is_valid(), "{name}: {:?}", sound.check);
        }
    }

    /// A biquadratic patch over the unit square with these knots.
    fn creased_surface(u_knots: &[f64], v_knots: &[f64]) -> Surface {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::math::{CPoint, NOW};
        use crate::nurbs::srf_basic::Surface as NlSurface;
        let (nu, nv) = (u_knots.len() - 3, v_knots.len() - 3);
        let net: Vec<Vec<CPoint>> = (0..nu)
            .map(|i| {
                (0..nv)
                    .map(|j| {
                        let h = 0.1 * ((i * 7 + j * 3) % 5) as f64 - 0.2;
                        let (u, v) = (i as f64 / (nu - 1) as f64, j as f64 / (nv - 1) as f64);
                        CPoint::new(u, v, h, NOW)
                    })
                    .collect()
            })
            .collect();
        let nl = NlSurface::new(net, 2, 2, u_knots.to_vec(), v_knots.to_vec()).unwrap();
        Surface::from(BSplineSurface::from_nurb(nl, false))
    }

    /// The four sides of the box from `lo` to `hi` in UV, counterclockwise.
    fn box_sides(lo: [f64; 2], hi: [f64; 2]) -> Vec<Curve> {
        let corners = [lo, [hi[0], lo[1]], hi, [lo[0], hi[1]]];
        (0..4)
            .map(|i| {
                let (a, b) = (corners[i], corners[(i + 1) % 4]);
                Curve::from(Line::from_points(
                    Point3::new(a[0], a[1], 0.0),
                    Point3::new(b[0], b[1], 0.0),
                    2,
                ))
            })
            .collect()
    }

    /// solidcraft#31818: a vertex loop point between a curved side and the chords that side is
    /// classified by. Two loops on one piece of a surface creased in U, the point in the second
    /// loop and on the first one's side of a chord, and a point as near its arc on the other
    /// side.
    ///
    /// The round loop is four quarter arcs about (0.25, 0.75), radius 0.1, beside a box: chords
    /// of 15 degrees or less leave the point outside, in neither loop, and the first loop's face
    /// took it. The bitten loop is a box with a half circle of radius 0.1 about (0.25, 0.3) taken
    /// out of its top side, the second loop the half disk of radius 0.0998 in the bite: the
    /// bite's chords cut across the half disk, whose point the first loop took.
    #[test]
    fn a_vertex_loop_point_beside_an_arc_goes_to_the_loop_it_lies_in() {
        use crate::curve::ellipse::{Ellipse, EllipseOptions};
        let k = Kernel::default();
        let arc = |center: [f64; 2], radius: f64, from: f64, to: f64| {
            let mut c = Curve::from(
                Ellipse::new_circle(
                    &k,
                    Point3::new(center[0], center[1], 0.0),
                    Vec3::X,
                    Vec3::Y,
                    Extent1d::from_min_max(from, to),
                    radius,
                    &EllipseOptions::default(),
                )
                .unwrap(),
            );
            c.convert_to_2d(&k).unwrap();
            c
        };
        let side = |a: [f64; 2], b: [f64; 2]| {
            let at = |p: [f64; 2]| Point3::new(p[0], p[1], 0.0);
            Curve::from(Line::from_points(at(a), at(b), 2))
        };
        let round: Vec<Curve> = [0.0, 90.0, 180.0, 270.0]
            .map(|d| arc([0.25, 0.75], 0.1, d, d + 90.0))
            .into();
        // (the bite is run clockwise: its arcs reversed)
        let bite = [0.25, 0.3];
        let bitten = vec![
            side([0.1, 0.1], [0.4, 0.1]),
            side([0.4, 0.1], [0.4, 0.3]),
            side([0.4, 0.3], [0.35, 0.3]),
            arc(bite, 0.1, 270.0, 360.0),
            arc(bite, 0.1, 180.0, 270.0),
            side([0.15, 0.3], [0.1, 0.3]),
            side([0.1, 0.3], [0.1, 0.1]),
        ];
        let mut bitten_ways = vec![OrientType::Same; 7];
        bitten_ways[3] = OrientType::Opposite;
        bitten_ways[4] = OrientType::Opposite;
        let r = 0.0998;
        // (as many curves as the bitten loop: a piece's later faces are counted with its first
        // loops' counts, the upstream bug of the module docs)
        let half_disk = vec![
            arc(bite, r, 180.0, 225.0),
            arc(bite, r, 225.0, 270.0),
            arc(bite, r, 270.0, 315.0),
            arc(bite, r, 315.0, 360.0),
            side([0.25 + r, 0.3], [0.3, 0.3]),
            side([0.3, 0.3], [0.2, 0.3]),
            side([0.2, 0.3], [0.25 - r, 0.3]),
        ];
        let boxed = box_sides([0.1, 0.1], [0.4, 0.4]);
        let same = |n: usize| vec![OrientType::Same; n];
        // (the loops, their curves and ways, the arcs' centre, a corner of the second loop)
        let cases = [
            (
                "round",
                vec![4, 4],
                [boxed, round].concat(),
                same(8),
                [0.25, 0.75],
                [0.35, 0.75],
            ),
            (
                "bitten",
                vec![7, 7],
                [bitten, half_disk].concat(),
                [bitten_ways, same(7)].concat(),
                bite,
                [0.25 + r, 0.3],
            ),
        ];
        let plain = [0.0, 0.0, 0.0, 0.25, 0.5, 0.75, 1.0, 1.0, 1.0];
        let creased = [0.0, 0.0, 0.0, 0.25, 0.5, 0.5, 0.75, 1.0, 1.0, 1.0];
        let mut wrong = Vec::new();
        for (name, loops, uv_curves, orientations, centre, corner) in cases {
            // directions from the centre in steps of 1/48 turn over the lower right quarter,
            // so on and between the chords' ends, the point 0.0003 inside the second loop
            for step in 1..12 {
                let turn = -f64::from(step) * std::f64::consts::FRAC_PI_2 / 12.0;
                let reach = if name == "round" { 0.1 } else { r } - 3e-4;
                let uv = Point2::new(
                    centre[0] + reach * det::cos(turn),
                    centre[1] + reach * det::sin(turn),
                );
                let s = creased_surface(&creased, &plain);
                let p = s.evaluate_point(&k, uv).unwrap();
                let corner = s
                    .evaluate_point(&k, Point2::new(corner[0], corner[1]))
                    .unwrap();
                let input = FaceCurvesInput {
                    loops: loops.clone(),
                    curves_3d: None,
                    uv_curves: Some(uv_curves.clone()),
                    orientations: orientations.clone(),
                    loop_points: vec![p],
                };
                let at = format!("{name}, step {step}");
                let (made, mut b) = with_brep(|k, b, fenv| {
                    make_faces_with_curves(
                        k,
                        b,
                        None,
                        input,
                        s,
                        &unit_box(),
                        OrientType::Same,
                        fenv,
                    )
                });
                let made = made.unwrap_or_else(|e| panic!("{at}: {e}"));
                assert_eq!(made.faces.len(), 2, "{at}");
                let has = |f: FaceId, q: Point3| {
                    crate::topology::face::p4::vertices(&b, f, None, false, None)
                        .unwrap()
                        .iter()
                        .any(|&w| (b.vertex(w).unwrap().point - q).length() <= 1e-9)
                };
                let holders: Vec<FaceId> =
                    made.faces.iter().copied().filter(|&f| has(f, p)).collect();
                assert_eq!(holders.len(), 1, "{at}: one face has the point");
                if !has(holders[0], corner) {
                    wrong.push(at);
                    continue;
                }
                let mut k = Kernel::default();
                let sound = crate::topology::brep::validation::soundness(&mut k, &mut b).unwrap();
                assert!(sound.check.is_valid(), "{at}: {:?}", sound.check);
            }
        }
        assert!(wrong.is_empty(), "on the other loop's face: {wrong:?}");
    }

    /// solidcraft#31818: a vertex loop's point goes to the face on the piece of the creased
    /// surface it lies on. Biquadratic patches over the unit square, creased (the middle knot
    /// doubled) at 0.5 in U, in V or in both, the full square as the loop and one point of the
    /// surface as a vertex loop. Upstream gave the point to the first face made, the piece
    /// below 0.5, so a point past the crease became a vertex of a face whose surface does not
    /// reach it, and the check's `Bad Vertex Gap` refused the B-rep (`crease_u` and `crease_uv`
    /// at uv (0.8, 0.5), `crease_v` at (0.5, 0.8)). Now every point is a vertex of the B-rep and it
    /// passes the check, wherever the point lies. A point off the surface is refused, the
    /// sentence naming it.
    ///
    /// Two loops on one piece, the second loop's face holding the point: with every point of a
    /// piece given to its first face, the point lay outside that face's loop, and on the
    /// surface creased both ways the first loop's own split refused it.
    #[test]
    fn a_vertex_loop_point_goes_to_the_piece_it_lies_on() {
        // degree 2, 4 spans: C1 throughout, or the middle knot doubled, a crease at 0.5
        let plain = vec![0.0, 0.0, 0.0, 0.25, 0.5, 0.75, 1.0, 1.0, 1.0];
        let creased = vec![0.0, 0.0, 0.0, 0.25, 0.5, 0.5, 0.75, 1.0, 1.0, 1.0];
        let input = |point: Point3, (lo, hi): (f64, f64)| FaceCurvesInput {
            loops: vec![4],
            curves_3d: None,
            uv_curves: Some(box_sides([lo, lo], [hi, hi])),
            orientations: vec![OrientType::Same; 4],
            loop_points: vec![point],
        };
        let make = |s: Surface, point: Point3, across: (f64, f64)| {
            with_brep(|k, b, fenv| {
                make_faces_with_curves(
                    k,
                    b,
                    None,
                    input(point, across),
                    s,
                    &unit_box(),
                    OrientType::Same,
                    fenv,
                )
            })
        };
        let surfaces = [
            ("crease_u", (&creased, &plain)),
            ("crease_v", (&plain, &creased)),
            ("crease_uv", (&creased, &creased)),
        ];
        for (name, (u_knots, v_knots)) in surfaces {
            for uv in [[0.2, 0.5], [0.8, 0.5], [0.5, 0.2], [0.5, 0.8]] {
                let k = Kernel::default();
                let s = creased_surface(u_knots, v_knots);
                let p = s.evaluate_point(&k, Point2::new(uv[0], uv[1])).unwrap();
                let (made, mut b) = make(s, p, (0.0, 1.0));
                let made = made.unwrap_or_else(|e| panic!("{name} at {uv:?}: {e}"));
                assert!(!made.faces.is_empty(), "{name} at {uv:?}: no face");
                let nearest = b
                    .vertices()
                    .ids()
                    .map(|v| {
                        let q = b.vertex(v).unwrap().point;
                        det::hypot(det::hypot(q.x - p.x, q.y - p.y), q.z - p.z)
                    })
                    .fold(f64::INFINITY, f64::min);
                assert!(
                    nearest <= 1e-12,
                    "{name} at {uv:?}: the point's vertex is {nearest} off"
                );
                let mut k = Kernel::default();
                let sound = crate::topology::brep::validation::soundness(&mut k, &mut b).unwrap();
                assert!(
                    sound.check.is_valid(),
                    "{name} at {uv:?}: {:?}",
                    sound.check
                );
            }
        }

        // a point 1 above the surface's point at uv (0.8, 0.5): on no piece
        let k = Kernel::default();
        let s = creased_surface(&creased, &plain);
        let on = s.evaluate_point(&k, Point2::new(0.8, 0.5)).unwrap();
        let p = Point3::new(on.x, on.y, on.z + 1.0);
        let (made, _) = make(s, p, (0.0, 1.0));
        let e = made.unwrap_err();
        assert_eq!(e.kind(), ErrorKind::InvalidInput, "{e}");
        let text = e.to_string();
        assert!(
            text.contains("lies on no piece of the creased surface that bounds a face"),
            "{text}"
        );
        assert!(
            text.contains(&format!("({}, {}, {})", p.x, p.y, p.z)),
            "{text}"
        );

        // the loop on one quarter of the surface creased both ways, the point on the quarter
        // beside it across the V crease, which no loop is on: refused, not a face left out
        let s = creased_surface(&creased, &creased);
        let p = s.evaluate_point(&k, Point2::new(0.2, 0.8)).unwrap();
        let (made, _) = make(s, p, (0.1, 0.4));
        let e = made.unwrap_err();
        assert_eq!(e.kind(), ErrorKind::InvalidInput, "{e}");

        // two loops on the piece below the U crease, one each side of v = 0.5, the point in
        // either: its face is the one whose corners it lies between
        for (name, (u_knots, v_knots)) in surfaces {
            for v in [0.25, 0.75] {
                let s = creased_surface(u_knots, v_knots);
                let p = s.evaluate_point(&k, Point2::new(0.25, v)).unwrap();
                let corner = s.evaluate_point(&k, Point2::new(0.1, v - 0.15)).unwrap();
                let two = FaceCurvesInput {
                    loops: vec![4, 4],
                    curves_3d: None,
                    uv_curves: Some(
                        [
                            box_sides([0.1, 0.1], [0.4, 0.4]),
                            box_sides([0.1, 0.6], [0.4, 0.9]),
                        ]
                        .concat(),
                    ),
                    orientations: vec![OrientType::Same; 8],
                    loop_points: vec![p],
                };
                let (made, mut b) = with_brep(|k, b, fenv| {
                    make_faces_with_curves(k, b, None, two, s, &unit_box(), OrientType::Same, fenv)
                });
                let made = made.unwrap_or_else(|e| panic!("{name} at v {v}: {e}"));
                assert_eq!(made.faces.len(), 2, "{name} at v {v}");
                let has = |f: FaceId, at: Point3| {
                    crate::topology::face::p4::vertices(&b, f, None, false, None)
                        .unwrap()
                        .iter()
                        .any(|&w| (b.vertex(w).unwrap().point - at).length() <= 1e-12)
                };
                let holders: Vec<FaceId> =
                    made.faces.iter().copied().filter(|&f| has(f, p)).collect();
                assert_eq!(holders.len(), 1, "{name} at v {v}: one face has the point");
                assert!(
                    has(holders[0], corner),
                    "{name} at v {v}: the point is on the other loop's face"
                );
                let mut k = Kernel::default();
                let sound = crate::topology::brep::validation::soundness(&mut k, &mut b).unwrap();
                assert!(sound.check.is_valid(), "{name} at v {v}: {:?}", sound.check);
            }
        }
    }

    #[test]
    fn a_square_reaches_the_face_construction_and_restores_editing() {
        let square = vec![
            line([0.0, 0.0, 0.0], [1.0, 0.0, 0.0]),
            line([1.0, 0.0, 0.0], [1.0, 1.0, 0.0]),
            line([1.0, 1.0, 0.0], [0.0, 1.0, 0.0]),
            line([0.0, 1.0, 0.0], [0.0, 0.0, 0.0]),
        ];
        // the wire edges are made; the face itself stops in MakeFaceTopology
        let (r, b) = with_brep(|k, b, fenv| {
            create_planar_face_with_3d_curves(k, b, None, &square, 1e-6, fenv)
        });
        match r {
            Ok(face) => assert!(face.is_some()),
            Err(e) => assert!(e.is_unported(), "{e}"),
        }
        assert!(!b.editing_enabled());
        let (r, b) = with_brep(|k, b, fenv| {
            create_face_in_region_from_surface(k, b, None, Some(plane()), &unit_box(), fenv)
        });
        match r {
            Ok(m) => assert_eq!(b.face(m.face).unwrap().rectangular_trim, 1),
            Err(e) => assert!(e.is_unported(), "{e}"),
        }
        assert!(!b.editing_enabled());
    }

    /// The faces `make_faces_with_curves` makes on a roof `z = 0.4 min(u, 1 - u)` over the
    /// unit square, creased along u = 0.5, from the outline [0.05, 0.95]^2 with `holes`
    /// ([u0, v0, u1, v1] each) cut from it: their areas and the check's failures.
    fn roof_faces_with_holes(holes: &[[f64; 4]]) -> (Vec<f64>, Vec<String>) {
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::nurbs::math::CPoint;
        use crate::nurbs::srf_basic::Surface as NlSurface;

        let net = (0..3)
            .map(|i| {
                (0..2)
                    .map(|j| {
                        let z = if i == 1 { 0.2 } else { 0.0 };
                        CPoint::new(0.5 * f64::from(i), f64::from(j), z, 1.0)
                    })
                    .collect()
            })
            .collect();
        let nl = NlSurface::new(
            net,
            1,
            1,
            vec![0.0, 0.0, 0.5, 1.0, 1.0],
            vec![0.0, 0.0, 1.0, 1.0],
        )
        .unwrap();
        let roof = Surface::from(BSplineSurface::from_nurb(nl, false));
        let uv_line = |a: [f64; 2], b: [f64; 2]| {
            Curve::from(Line::from_points(
                Point3::new(a[0], a[1], 0.0),
                Point3::new(b[0], b[1], 0.0),
                2,
            ))
        };
        let rect = |[u0, v0, u1, v1]: [f64; 4]| {
            vec![
                uv_line([u0, v0], [u1, v0]),
                uv_line([u1, v0], [u1, v1]),
                uv_line([u1, v1], [u0, v1]),
                uv_line([u0, v1], [u0, v0]),
            ]
        };
        let mut uv_curves = rect([0.05, 0.05, 0.95, 0.95]);
        let mut orientations = vec![OrientType::Same; 4];
        for &hole in holes {
            // a hole: the square's curves in reverse order, each run against
            uv_curves.extend(rect(hole).into_iter().rev());
            orientations.extend([OrientType::Opposite; 4]);
        }
        let input = FaceCurvesInput {
            loops: vec![4; 1 + holes.len()],
            curves_3d: None,
            uv_curves: Some(uv_curves),
            orientations,
            loop_points: Vec::new(),
        };
        let (made, _) = with_brep(|k, b, fenv| {
            let made = make_faces_with_curves(
                k,
                b,
                None,
                input,
                roof,
                &unit_box(),
                OrientType::Same,
                fenv,
            )
            .unwrap();
            let areas: Vec<f64> = made
                .faces
                .iter()
                .map(|&f| crate::mass::integrator::properties::face_area(k, b, f, 1e-10).unwrap())
                .collect();
            let check = crate::topology::brep::validation::soundness(k, b)
                .unwrap()
                .check;
            let failures: Vec<String> = check.failures().map(|f| f.name.to_string()).collect();
            (areas, failures)
        });
        made
    }

    /// (solidcraft#29698) A hole across a surface's crease: the crease splits the face in
    /// two, and each half has half the hole in its outline. The splitter read the hole's
    /// curves, which its loop runs against, from the wrong end, and upstream refused the
    /// iso segment from the outline to the hole, so no face was made. Each half is
    /// `(0.45 * 0.9 - 0.2 * 0.4) * sqrt(1 + 0.4^2)`.
    #[test]
    fn a_hole_across_a_crease_leaves_half_of_it_in_each_face() {
        let (areas, failures) = roof_faces_with_holes(&[[0.3, 0.3, 0.7, 0.7]]);
        assert_eq!(areas.len(), 2, "{areas:?}");
        assert!(failures.is_empty(), "{failures:?}");
        let half = (0.45 * 0.9 - 0.2 * 0.4) * 1.16_f64.sqrt();
        for area in areas {
            assert!((area - half).abs() < 1e-9 * half, "{area} against {half}");
        }
    }

    /// Two holes across the crease, one above the other: along the crease the first
    /// segment joins the outline to the lower hole, the second joins that loop to the upper
    /// hole, and the third splits the joined loop in two. Each half is
    /// `(0.45 * 0.9 - 0.2 * 0.2 - 0.2 * 0.25) * sqrt(1 + 0.4^2)`.
    #[test]
    fn two_holes_across_a_crease_leave_half_of_each_in_each_face() {
        let (areas, failures) =
            roof_faces_with_holes(&[[0.3, 0.15, 0.7, 0.35], [0.3, 0.6, 0.7, 0.85]]);
        assert_eq!(areas.len(), 2, "{areas:?}");
        assert!(failures.is_empty(), "{failures:?}");
        let half = (0.45 * 0.9 - 0.2 * 0.2 - 0.2 * 0.25) * 1.16_f64.sqrt();
        for area in areas {
            assert!((area - half).abs() < 1e-9 * half, "{area} against {half}");
        }
    }
}
