//! Tools for trimmed surfaces (`SmTrimmingTools`): ordering curves into planar loops and
//! finding the outer loops, trimming a surface with model-space curves, checking and
//! repairing the trim loops of a face (UV gaps, backwards seam curves, loop order and
//! orientation), and the UV iso-curve tests these use. The loop helper classes
//! (`SmCurveLoops`, `SmIsoXSectSegment`, `SmCurveIntersections`) are in [`curve_loops`].
//!
//! Upstream: `source/SMLib/src/SmTrimmingTools.cpp`, `source/SMLib/inc/SmTrimmingTools.h`.
//!
//! | Rust                                         | Upstream                                                  |
//! |----------------------------------------------|-----------------------------------------------------------|
//! | [`TYPE`], [`class_type`]                     | `SmTrimmingTools_TYPE`, `SmTrimmingTools::GetClassType`   |
//! | [`trim_surface_with_model_space_curves`], [`TrimInput`] | `SmTrimmingTools::TrimSurfaceWithModelSpaceCurves` (region overload) |
//! | [`loop_uv_curves_present`], [`face_uv_curves_present`] | `SmTrimmingTools::AreUVCurvesPresent` (loop, face) |
//! | [`create_uv_trim_curves`]                    | `SmTrimmingTools::CreateUVTrimCurves` (face)              |
//! | [`clear_uv_trim_curves`]                     | `SmTrimmingTools::ClearUVTrimCurves` (face)               |
//! | [`split_at_seams`]                           | `SmTrimmingTools::SplitAtSeams` (face)                    |
//! | [`fix_loop_tiny_parameter_space_gaps`], [`fix_face_tiny_parameter_space_gaps`] | `SmTrimmingTools::FixTrimLoopTinyParameterSpaceGaps` (loop, face) |
//! | [`ensure_last_edgeuse_uv_correct`]           | `SmTrimmingTools::EnsureLastEdgeuseUVCorrect`             |
//! | [`fix_backwards_outer_loop_on_seam`]         | `SmTrimmingTools::FixBackwardsOuterLoopOnSeam`            |
//! | [`fix_loop_orientation`], [`fix_face_loop_orientations`] | `SmTrimmingTools::FixTrimLoopOrientation` (loop, face) |
//! | [`fix_trim_loop_order`]                      | `SmTrimmingTools::FixTrimLoopOrder`                       |
//! | [`order_curves_into_loops`], [`OrderedLoops`] | `SmTrimmingTools::OrderCurvesIntoLoops`                  |
//! | `next_round_the_vertex` (private)           | fork-only `sm_NextRoundTheVertex` (WR-591)                |
//! | [`find_outer_loops`]                         | `SmTrimmingTools::FindOuterLoops`                         |
//! | [`check_face`], [`check_faces`]              | `SmTrimmingTools::CheckFace`, `CheckFaces`                |
//! | [`is_loop_uv_gap_within_tolerance`]          | `sm_IsLoopUVGapWithinTolerance` (static)                  |
//! | [`check_loop`]                               | `SmTrimmingTools::CheckLoop`                              |
//! | [`edge_uv_extremes`], [`EdgeUvExtremes`], [`edge_uv_ends`] | `SmTrimmingTools::GetEdgeUVExtremes` (with and without weights) |
//! | [`surface_continuity_check`]                 | `SmTrimmingTools::SurfaceContinuityCheck`                 |
//! | [`mirror_curve`]                             | `SmTrimmingTools::MirrorCurve`                            |
//! | [`is_iso_curve_at`]                          | `SmTrimmingTools::IsIsoCurve(curve, side, low, tol)`      |
//! | [`is_iso_curve`]                             | `SmTrimmingTools::IsIsoCurve(curve, &side, &param)`       |
//! | [`is_iso_curve_on_seam`]                     | `SmTrimmingTools::IsIsoCurveOnSeam`                       |
//! | [`min`]                                      | `SmTrimmingTools::Min`                                    |
//!
//! Deviations:
//! - **Not upstream (WR-591; SolidCraft change, tangency-labs/smlib 9209e76).** Where
//!   several curve ends meet at a vertex, [`order_curves_into_loops`] goes on along the end next round the
//!   vertex from the arriving curve (`next_round_the_vertex`, the fork's
//!   `sm_NextRoundTheVertex`) instead of the first by index, turning about one normal
//!   for the whole list (`loops_turn_normal`, tangency-labs/smlib b0ee3f9).
//! - **Not upstream (solidcore#3659, #32151).** [`order_curves_into_loops`] takes the
//!   plane normal of multiple loops from the sum of their chord area vectors, each taken
//!   about the loop's first point, instead of averaging their unit normals. For each
//!   closed loop with a certified chord area vector, upstream's Newell sum about the
//!   origin is kept only when its Higham rounding bound certifies accuracy across the
//!   loop's radius and agrees with the chord area normal within their combined rounding
//!   bound; otherwise the loop uses its chord area normal directly (so an off-origin
//!   sliver with a sub-tolerance gap keeps its plane normal even when Newell tilts or
//!   cancels to zero). Open chains and loops with no certified chord area keep upstream's
//!   Newell normal or refusal.
//! - **Object model.** Faces, loops and edge uses are ids into a [`Brep`]; the static
//!   methods are free functions taking the B-rep (and the [`Kernel`] where tolerances or
//!   solves are read). Out-params are return values. A UV trim curve is the
//!   [`Curve`] an edge use (or its mate, `GetUVTrimCurve`) holds; edits go to that slot.
//!   A `SmBSplineCurve` method on it runs on the B-spline kind, or on the B-spline part
//!   of an `SmLine`, `SmEllipse`, `SmHyperbola` or `SmParabola` (all `SmBSplineCurve`s;
//!   a conic whose `MakeNurb` failed has the null NURB upstream dereferences:
//!   [`SolidError::InvalidInput`]).
//! - **Null pointers.** `SM_ASSERT`s are compiled out of the reference build. Where
//!   upstream dereferences a null pointer (a loop without loop use, a face without
//!   surface or loops, an edge use whose UV trim curve or vertex use is missing where it
//!   is used, ...) the port returns [`SolidError::InvalidInput`]. `SER` / `NER` returns
//!   are a [`TopologyFailure`](crate::error::topology::TopologyFailure) with the upstream code (`SM_ERR`, `SM_ERR_NULL_POINTER`,
//!   `SM_ERR_INVALID_INPUT` for a failed `Unitize`).
//! - **Projected seam endpoints (WR-440, #530), not upstream.** `CheckLoop` lifts
//!   only an end obtained from vertex projection to its nearest period in a closed
//!   direction, where upstream compares the raw UV values and reports a one-period
//!   seam jump as `SM_ERR`. Exact UV trim jumps remain errors, and the
//!   physical gap uses the original parameters.
//! - **Assert reports.** `pAList` is an optional [`AssertArray`]. The release build tests
//!   every predicate (`eTestLevel < SM_LEVEL_0` is never true), so `eTestLevel` and
//!   `pTestRequests` (unused) are dropped. A face or loop is named in a report by
//!   [`topo_key`].
//! - **Consumed inputs.** `TrimSurfaceWithModelSpaceCurves` takes its curves and surface
//!   by value (upstream deletes them on early errors and hands them to the B-rep
//!   otherwise). The region overload is ported; the `SmBrep*&` overload is not part of
//!   this unit.
//! - **`OrderCurvesIntoLoops`** takes the curves as a slice (no null entries: upstream
//!   skips a null curve when collecting end points, which shifts every later curve's
//!   end points, then dereferences it in the planarity test). Its outputs name curves by
//!   index into the slice. A loop found open or compound (upstream's tentative
//!   `sRet = SM_ERR`) and a curve off the plane (`return SM_ERR` after all outputs are
//!   set) are reported in [`OrderedLoops`] rather than as an error, so the outputs
//!   upstream sets stay observable; [`OrderedLoops::status`] gives upstream's status.
//! - **`FindOuterLoops`** reorders index lists; the plane normal is `&mut` because the
//!   point sequences unitize it in place (`SmPointSet3d` with `pOptNormal`). A failing
//!   `Tessellate`, whose status upstream ignores, is returned.
//! - **`IsIsoCurve(curve, side, low, tol)`** returns `SER(GetCanonical)`'s nonzero
//!   status as an `SmBoolean` upstream, so a curve without NURB counts as an iso curve
//!   (WR-97). Here a failing `GetCanonical` propagates as `Err`
//!   ([`is_iso_curve_at`], and through it [`is_iso_curve`] and
//!   [`fix_backwards_outer_loop_on_seam`]).
//!   `MirrorCurve` keeps the Euclidean control points `GetCanonical` returns, where
//!   upstream divides rational control points by their weights a second time (WR-98).
//! - **`FindOuterLoops`** with a loop of zero area reads past its arrays upstream
//!   (UB-119): [`SolidError::InvalidInput`]. A null curve of `OrderCurvesIntoLoops`
//!   (UB-120) cannot be passed.
//! - **`CheckLoop`** takes the surface separately, as upstream; `CheckFace` passes a
//!   copy of the face's surface (the edge use UV extremes need the B-rep mutably).
//!   Its gap limit also honours a shared vertex's zone tolerance (WR-381, #476);
//!   upstream uses only the edge intersection tolerance and rejects consistent widened
//!   vertices.
//! - **Callees.** `SmBrep::MakeFaceWithCurves` (`topology.brep_p7`) and
//!   `SmBrep::MakeFacesWithCurves` (`topology.brep_p8`) call their ports. Unported callees
//!   return [`SolidError::Unported`]: `SmFace::FlipFaceOrientation` and `SmFace::SplitAtSeam` (`topology.face_p1`),
//!   `SmFace::GetEdges` and `SmFace::HasSeamProblem` (`topology.face_p4`).
//! - The other members of the class (`FindLoopCurveOrientations`,
//!   `ComputeLoopOrientation`, `CopyNonDegenerate`, `OrientUVLoops`,
//!   `ApproximateLengthThroughSurface`, `IsCurveOnSurfaceDegenerate`,
//!   `CheckLoopForMiniHourglass`, `CheckTessellation`, `CheckFaceUVSeamJumps`,
//!   `RecreateUVTrimCurves`, `RedropUVTrimCurves`, the `SmBrep` overloads,
//!   `TrimSurfaceWithParameterSpaceCurves`, `IsIsoCurve(curve, surface, ...)`) are not
//!   reached by in-scope code (the port's call graph) and are not ported.

pub mod curve_loops;

use crate::math::det;
use std::borrow::Cow;

use crate::curve::curve::p2::CurveKind;
use crate::curve::curve::Curve;
use crate::error::topology::TopologyFailure;
use crate::error::{
    EntityRef, Failure, Result, SolidError, SM_ERR_INVALID_INPUT, SM_ERR_NULL_POINTER,
};
use crate::geom::assert_array::{AssertArray, AssertReport, ObjectKey, ReportSpec};
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::extent3d::Extent3d;
use crate::geom::geom_utility::p2::ContinuityType;
use crate::geom::point_set::{PointContainment, PointSequence};
use crate::geom::tol::{self, SmallTopoType, ZONE_TOL_3D};
use crate::geom::tools::find_first_point_within_tol_to_pnt;
use crate::geom::vector2d::Point2;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3, EFF_ZERO_SQRT, PI, UNDEF_DOUBLE};
use crate::nurbs::b_spline_curve::p2::BoundingBoxRequest;
use crate::nurbs::b_spline_curve::{BSplineCurve, CanonicalData};
use crate::nurbs::b_spline_curve_n_lib::TrimMode;
use crate::nurbs::b_spline_surface::p1::SurfParamType;
use crate::nurbs::b_spline_surface::p2::IsoCurveOptions;
use crate::nurbs::b_spline_surface::BSplineSurface;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::face::p2 as fp2;
use crate::topology::loopuse as lu1;
use crate::topology::vertexuse as vu1;
use crate::topology::{Brep, EdgeId, EdgeuseId, FaceId, LoopId, RegionId};

const OP: &str = "topology::trimming_tools";

/// `SmTrimmingTools_TYPE` (`CONT_BASE_TYPE + 225`).
pub const TYPE: i64 = 12225;

/// `SmFace_TYPE` (`TOPO_BASE_TYPE + 2`), the owner type of a face report.
const FACE_TYPE: i64 = 16002;
/// `SmLoop_TYPE` (`TOPO_BASE_TYPE + 3`), the owner type of a loop report.
const LOOP_TYPE: i64 = 16003;

/// `SM_LIST_2`: the `CheckFace` label table.
const LIST_CHECK_FACE: u64 = 2;
/// `SM_LIST_3`: the `CheckLoop` label table.
const LIST_CHECK_LOOP: u64 = 3;

/// `SmTrimmingTools::GetClassType` (static): [`TYPE`].
#[must_use]
pub const fn class_type() -> i64 {
    TYPE
}

/// `SmTrimmingTools::Min`: `a` when `a < b`, else `b`.
#[must_use]
pub fn min(a: f64, b: f64) -> f64 {
    if a < b {
        a
    } else {
        b
    }
}

fn null(reason: &'static str) -> SolidError {
    SolidError::invalid_input(OP, reason)
}

/// A topology failure of the trimming tools ([`SolidError::topology`]).
pub(crate) fn failure(cause: TopologyFailure) -> SolidError {
    SolidError::topology(OP, cause)
}

/// [`failure`] with the status of the site it replaces, where that is not the cause's own.
pub(crate) fn failure_with_status(cause: TopologyFailure, status: i32) -> SolidError {
    Failure::new(OP, cause).with_status(status).into_error()
}

/// A defect ([`TopologyFailure::Defect`]): a link of the B-rep or a surface the trim holds
/// is gone, with the status `SM_ERR_NULL_POINTER` of the `NER` it replaces.
fn broken_link(why: &'static str) -> SolidError {
    failure_with_status(TopologyFailure::Defect { why }, SM_ERR_NULL_POINTER)
}

/// Why the retained transfer is gone after the early checks read its surface.
const SURFACE_CHECKED: &str = "the retained transfer is gone, though the early checks just \
                               read its surface and nothing between takes it";

/// The identity a face or loop has in an assert report (upstream compares pointers):
/// its `SmTopoTypes.h` code in the high bits and its arena index in the low ones.
#[must_use]
pub fn topo_key(e: EntityRef) -> ObjectKey {
    let (ty, index) = match e {
        EntityRef::Face(f) => (FACE_TYPE, f.index()),
        EntityRef::Loop(l) => (LOOP_TYPE, l.index()),
        other => (0, other_index(other)),
    };
    ObjectKey(((ty as u64) << 32) | u64::from(index))
}

fn other_index(e: EntityRef) -> u32 {
    match e {
        EntityRef::Edge(x) => x.index(),
        EntityRef::Edgeuse(x) => x.index(),
        EntityRef::Vertex(x) => x.index(),
        _ => 0,
    }
}

/// The `SM_ASSERT_OBJ_VALUE_REPORT` / `SM_ASSERT_OBJ_BOOLEAN_REPORT` macros (release
/// build) with `this` = `owner` (a face or loop of type `owner_type`): `true` when
/// `passed`; otherwise, with a list, a report for test `test_index` of table
/// `list_index` is added unless an equal one is there. `tol` / `val` are
/// [`UNDEF_DOUBLE`] for a boolean report.
#[allow(clippy::too_many_arguments)]
fn report(
    alist: &mut Option<&mut AssertArray>,
    owner: EntityRef,
    owner_type: i64,
    owner_string: &'static str,
    list_index: u64,
    test_index: u64,
    passed: bool,
    tol: f64,
    val: f64,
) -> Result<bool> {
    if passed {
        if let Some(l) = alist.as_deref_mut() {
            l.set_last_add(false);
        }
        return Ok(true);
    }
    if let Some(l) = alist.as_deref_mut() {
        let key = topo_key(owner);
        let r = AssertReport::new(ReportSpec {
            reporter: Some(key),
            test_index,
            test_class: TYPE,
            owner: Some(key),
            owner_type,
            owner_type_string: Some(owner_string),
            other: None,
            other_type: 0,
            other_type_string: Some("NULL"),
            tol3d: if tol == UNDEF_DOUBLE {
                tol
            } else {
                tol::tol3d(tol)
            },
            value: val,
            list_index,
            message: None,
        })?;
        l.add_unique_delete_duplicate(r);
    }
    Ok(false)
}

// ---- unported callees -------------------------------------------------------------------

/// `SmBrep::SetTolerance(d3DTolerance)` (the double becomes an `SmZoneTol3d`; default
/// arguments).
fn brep_set_tolerance(k: &Kernel, b: &mut Brep, tol: f64) -> Result<()> {
    crate::topology::brep::p2::set_tolerance(k, b, tol::zone_tol3d(k, tol), true, true)
}

/// `SmBrep::MakeFaceWithCurves(region, loops, 3d curves, NULL, ...)` (unit
/// `topology.brep_p7`). The new face owns the surface under the caller's face identity.
fn make_face_with_curves(
    k: &mut Kernel,
    b: &mut Brep,
    region: RegionId,
    input: TrimInput,
    env: &mut crate::topology::edge::NotifyEnv<'_>,
) -> Result<FaceId> {
    let TrimInput {
        loop_counts,
        curves,
        orientations,
        loop_points,
        surface,
        uv_domain,
        surface_orientation,
    } = input;
    let curves_input = crate::topology::brep::p7::FaceCurvesInput {
        loops: loop_counts,
        curves_3d: Some(curves.into_iter().map(Some).collect()),
        uv_curves: None,
        orientations,
        loop_points,
    };
    let key_of = env.key_of;
    let face_ref = |f: FaceId| key_of(EntityRef::Face(f));
    let made = crate::topology::brep::p7::make_face_with_curves(
        k,
        b,
        Some(region),
        curves_input,
        surface,
        &uv_domain,
        surface_orientation,
        None,
        &face_ref,
        env,
    )?;
    // (upstream adds the new face pointer as is)
    made.face
        .ok_or_else(|| SolidError::invalid_input(OP, "MakeFaceWithCurves made no face"))
}

/// `SmBrep::MakeFacesWithCurves(region, loops, 3d curves, NULL, ...)` (unit
/// `topology.brep_p8`). Each new face owns its surface under the caller's face identity,
/// as [`make_face_with_curves`].
fn make_faces_with_curves(
    k: &mut Kernel,
    b: &mut Brep,
    region: RegionId,
    input: TrimInput,
    env: &mut crate::topology::edge::NotifyEnv<'_>,
) -> Result<Vec<FaceId>> {
    let TrimInput {
        loop_counts,
        curves,
        orientations,
        loop_points,
        surface,
        uv_domain,
        surface_orientation,
    } = input;
    let curves_input = crate::topology::brep::p7::FaceCurvesInput {
        loops: loop_counts,
        curves_3d: Some(curves.into_iter().map(Some).collect()),
        uv_curves: None,
        orientations,
        loop_points,
    };
    let key_of = env.key_of;
    let face_ref = |f: FaceId| key_of(EntityRef::Face(f));
    let mut marks = crate::topology::topology_traverser::Marks::default();
    let mut fenv = crate::topology::brep::p8::FaceBuildEnv {
        env,
        marks: &mut marks,
        this_face: &face_ref,
    };
    let made = crate::topology::brep::p8::make_faces_with_curves(
        k,
        b,
        Some(region),
        curves_input,
        surface,
        &uv_domain,
        surface_orientation,
        &mut fenv,
    )?;
    Ok(made.faces)
}

/// `SmFace::CreateUVTrimCurves(FALSE, NULL, NULL, ...)`.
fn face_create_uv_trim_curves(k: &Kernel, b: &mut Brep, f: FaceId) -> Result<()> {
    crate::topology::face::p3::create_uv_trim_curves(k, b, f, false, None).map(|_| ())
}

/// `SmFace::ComputeLoopOrientation(loop, orientation)` (default arguments: no UV
/// bounds, `bDo3DLoopComputation = FALSE`).
fn face_compute_loop_orientation(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    l: LoopId,
) -> Result<OrientType> {
    crate::topology::face::p3::compute_loop_orientation(k, b, f, l, None, false)
}

/// `SmFace::FlipFaceOrientation` (unit `topology.face_p1`).
fn face_flip_face_orientation(b: &mut Brep, f: FaceId) -> Result<()> {
    crate::topology::face::p1::flip_face_orientation(b, f)
}

/// `SmFace::GetEdges` (unit `topology.face_p4`).
fn face_edges(b: &Brep, f: FaceId) -> Result<Vec<EdgeId>> {
    crate::topology::face::p4::edges(b, f, None, false, None)
}

use crate::topology::brep::p1::HealLoopHandle;

/// `SmFace::HasSeamProblem(rCrvClassU, rCrvClassV, eCrossed, eMissing, eNearMiss)` (unit
/// `topology.face_p4`).
fn face_has_seam_problem(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
) -> Result<(
    bool,
    crate::intersect::curve_class::p1::CurveClassification<HealLoopHandle>,
    crate::intersect::curve_class::p1::CurveClassification<HealLoopHandle>,
    crate::topology::face::p1::SeamProblem,
)> {
    let check = crate::topology::face::p4::has_seam_problem_in_brep_mut(
        k,
        b,
        f,
        crate::topology::face::p4::HasSeamProblemOptions::default(),
    )?;
    Ok((
        check.has_problem,
        check.class_u,
        check.class_v,
        check.problem,
    ))
}

/// `SmFace::HasSeamProblem` and, when it reports one, `SmFace::SplitAtSeam` (unit
/// `topology.face_p1`) appending the new faces.
fn face_split_at_seam_problem(k: &mut Kernel, b: &mut Brep, f: FaceId) -> Result<Vec<FaceId>> {
    let (has, mut cu, mut cv, problem) = face_has_seam_problem(k, b, f)?;
    if !has {
        return Ok(Vec::new());
    }
    let split = crate::topology::face::p1::split_at_seam(
        k,
        b,
        f,
        &mut cu,
        &mut cv,
        problem,
        None,
        &|o: HealLoopHandle| match o {
            HealLoopHandle::Topo(EntityRef::Vertex(v)) => Some(EntityRef::Vertex(v)),
            _ => None,
        },
    )?;
    Ok(split.faces)
}

// ---- trimming a surface -----------------------------------------------------------------

/// The trimming data of [`trim_surface_with_model_space_curves`] (upstream's
/// `crCurveLoops` .. `eSurfaceOrientation` arguments).
#[derive(Debug)]
pub struct TrimInput {
    /// `crCurveLoops`: the number of curves in each loop (first loop outer).
    pub loop_counts: Vec<usize>,
    /// `cp3DCurves`: the curves ordered by loop, consumed.
    pub curves: Vec<Curve>,
    /// `crCurveOrientations`: each curve's orientation in its loop.
    pub orientations: Vec<OrientType>,
    /// `crLoopPoints`: points inside the outer loop that become vertex loops.
    pub loop_points: Vec<Point3>,
    /// `pSurface`: the surface to trim, consumed.
    pub surface: Surface,
    /// `crUVDomain`: the domain of the surface the face uses.
    pub uv_domain: Extent2d,
    /// `eSurfaceOrientation`: the face's orientation relative to the surface normal.
    pub surface_orientation: OrientType,
}

/// Model-space trim data, with the original surface retained separately.
#[derive(Debug)]
pub struct TrimCurvesInput {
    /// The number of curves in each loop.
    pub loop_counts: Vec<usize>,
    /// The trim curves, loop after loop.
    pub curves: Vec<Curve>,
    /// Each curve's orientation.
    pub orientations: Vec<OrientType>,
    /// A point of each loop.
    pub loop_points: Vec<Point3>,
    /// The surface's parameter domain.
    pub uv_domain: Extent2d,
    /// The surface's orientation.
    pub surface_orientation: OrientType,
}

/// Original surface location after a consuming trim attempt, including errors.
#[derive(Debug)]
pub enum TrimSurfaceLocation {
    /// The caller still owns the surface.
    Owned(Box<Surface>),
    /// The surface is installed on this face.
    Installed(FaceId),
    /// The trim tool destroyed the surface.
    Destroyed,
}

/// The native trim tool destroys inputs on early errors, but hands ownership to
/// the face builder after continuity validation. No surface copy is made here.
#[derive(Debug)]
pub struct TrimSurfaceTransfer {
    transfer: Option<crate::topology::brep::p6::FaceSurfaceTransfer>,
}

impl TrimSurfaceTransfer {
    /// A transfer that owns `surface`.
    pub const fn new(surface: Surface) -> Self {
        Self {
            transfer: Some(crate::topology::brep::p6::FaceSurfaceTransfer::new(surface)),
        }
    }

    /// Where the surface is now.
    pub fn into_location(self) -> Result<TrimSurfaceLocation> {
        use crate::topology::brep::p6::FaceSurfaceLocation;
        match self.transfer {
            None => Ok(TrimSurfaceLocation::Destroyed),
            Some(transfer) => match transfer.into_location()? {
                FaceSurfaceLocation::Owned(surface) => Ok(TrimSurfaceLocation::Owned(surface)),
                FaceSurfaceLocation::Installed(face) => Ok(TrimSurfaceLocation::Installed(face)),
            },
        }
    }
}

enum TrimSurfaceBackend<'a> {
    Legacy(Box<Surface>),
    Retained(&'a mut TrimSurfaceTransfer),
}

impl TrimSurfaceBackend<'_> {
    fn surface(&self) -> Result<&Surface> {
        match self {
            Self::Legacy(surface) => Ok(&**surface),
            Self::Retained(transfer) => transfer
                .transfer
                .as_ref()
                .and_then(crate::topology::brep::p6::FaceSurfaceTransfer::owned_surface)
                .ok_or_else(|| {
                    broken_link(
                        "the retained surface to trim is gone or installed before the trim, \
                         though the trim's transfer is made with it and gives it up only to \
                         the face it builds",
                    )
                }),
        }
    }

    fn destroy_early(&mut self) {
        if let Self::Retained(transfer) = self {
            transfer.transfer.take();
        }
    }
}

/// Consuming ORIGINAL-surface successor for the live cliff caller. The G1 path
/// retains the actual installed face even when later UV repair/checking fails.
/// Uses the native cliff flags: first loop outer, loops not pre-oriented, no seam split.
/// Non-G1 inputs therefore fail the native early check and are destroyed.
#[allow(clippy::too_many_arguments, clippy::fn_params_excessive_bools)]
pub fn trim_surface_with_model_space_curves_transfer(
    k: &mut Kernel,
    b: &mut Brep,
    region: Option<RegionId>,
    tol_3d: f64,
    input: TrimCurvesInput,
    transfer: &mut TrimSurfaceTransfer,
    env: &mut crate::topology::edge::NotifyEnv<'_>,
) -> Result<Vec<FaceId>> {
    trim_surface_impl(
        k,
        b,
        region,
        tol_3d,
        input,
        TrimSurfaceBackend::Retained(transfer),
        true,
        false,
        false,
        env,
    )
}

/// `TrimSurfaceWithModelSpaceCurves` (region overload): trims `input.surface` with the
/// model-space curve loops of `input` into one face (a G1 surface) or several (split at
/// its creases) in `region`, splits them at the surface seams when `may_cross_seam`,
/// repairs their trim loops (tiny UV gaps; loop order when `oriented_correctly`, else
/// backwards seam curves and loop orientations) and checks them with
/// [`check_faces`]. Returns the new faces. `first_is_outer` is only asserted upstream.
///
/// # Errors
///
/// `SM_ERR_NULL_POINTER` without region or when the region is not in the B-rep; `SM_ERR`
/// for a surface that is not G1 when the loops are not oriented correctly; those of the
/// callees; [`SolidError::Unported`] (`SmBrep::SetTolerance` and the face builders).
#[allow(clippy::fn_params_excessive_bools)]
pub fn trim_surface_with_model_space_curves(
    k: &mut Kernel,
    b: &mut Brep,
    region: Option<RegionId>,
    tol_3d: f64,
    input: TrimInput,
    first_is_outer: bool,
    oriented_correctly: bool,
    may_cross_seam: bool,
    env: &mut crate::topology::edge::NotifyEnv<'_>,
) -> Result<Vec<FaceId>> {
    let TrimInput {
        loop_counts,
        curves,
        orientations,
        loop_points,
        surface,
        uv_domain,
        surface_orientation,
    } = input;
    trim_surface_impl(
        k,
        b,
        region,
        tol_3d,
        TrimCurvesInput {
            loop_counts,
            curves,
            orientations,
            loop_points,
            uv_domain,
            surface_orientation,
        },
        TrimSurfaceBackend::Legacy(Box::new(surface)),
        first_is_outer,
        oriented_correctly,
        may_cross_seam,
        env,
    )
}

#[allow(clippy::too_many_arguments, clippy::fn_params_excessive_bools)]
fn trim_surface_impl(
    k: &mut Kernel,
    b: &mut Brep,
    region: Option<RegionId>,
    tol_3d: f64,
    input: TrimCurvesInput,
    mut surface: TrimSurfaceBackend<'_>,
    first_is_outer: bool,
    oriented_correctly: bool,
    may_cross_seam: bool,
    env: &mut crate::topology::edge::NotifyEnv<'_>,
) -> Result<Vec<FaceId>> {
    // Native SmObjDelete/SmObjsDelete remain active through these early checks.
    let early = (|| {
        let region = region.ok_or_else(|| {
            failure_with_status(TopologyFailure::NoRegionGiven, SM_ERR_NULL_POINTER)
        })?;
        if !b.region(region)?.in_brep {
            return Err(failure_with_status(
                TopologyFailure::NotInBrep,
                SM_ERR_NULL_POINTER,
            ));
        }
        let _ = first_is_outer; // SM_ASSERT only
        brep_set_tolerance(k, b, tol_3d)?;
        let g1_surface = surface_continuity_check(k, surface.surface()?)?;
        if !g1_surface && !oriented_correctly {
            return Err(failure(TopologyFailure::UnorientedLoopsOnNonG1Surface));
        }
        Ok((region, g1_surface))
    })();
    let (region, g1_surface) = match early {
        Ok(result) => result,
        Err(error) => {
            drop(input);
            surface.destroy_early();
            return Err(error);
        }
    };
    // Native clears the temporary cleanup immediately before MakeFace(s).
    let mut new_faces = match surface {
        TrimSurfaceBackend::Legacy(surface) => {
            let input = TrimInput {
                loop_counts: input.loop_counts,
                curves: input.curves,
                orientations: input.orientations,
                loop_points: input.loop_points,
                surface: *surface,
                uv_domain: input.uv_domain,
                surface_orientation: input.surface_orientation,
            };
            if g1_surface {
                vec![make_face_with_curves(k, b, region, input, env)?]
            } else {
                let faces = make_faces_with_curves(k, b, region, input, env)?;
                for &f in &faces {
                    clear_uv_trim_curves(b, f)?;
                }
                faces
            }
        }
        TrimSurfaceBackend::Retained(transfer) => {
            // Only the fixed cliff entry uses this backend. Its early native
            // !G1 && !oriented check already rejected non-G1 surfaces.
            debug_assert!(g1_surface);
            let key_of = env.key_of;
            let mut made = crate::topology::brep::p7::NewFace::default();
            crate::topology::brep::p7::make_face_with_curves_transfer(
                k,
                b,
                Some(region),
                crate::topology::brep::p7::FaceCurvesInput {
                    loops: input.loop_counts,
                    curves_3d: Some(input.curves.into_iter().map(Some).collect()),
                    uv_curves: None,
                    orientations: input.orientations,
                    loop_points: input.loop_points,
                },
                transfer
                    .transfer
                    .as_mut()
                    .ok_or_else(|| broken_link(SURFACE_CHECKED))?,
                &input.uv_domain,
                input.surface_orientation,
                None,
                &|face| key_of(EntityRef::Face(face)),
                env,
                &mut made,
            )?;
            vec![made
                .face
                .ok_or_else(|| SolidError::invalid_input(OP, "MakeFaceWithCurves made no face"))?]
        }
    };

    // when warned - split all new faces at seam boundaries
    if may_cross_seam {
        let mut split_faces = Vec::new();
        for ii in 0..new_faces.len() {
            let f = *new_faces.get(ii).ok_or_else(|| null("face index"))?;
            let this_split = split_at_seams(k, b, f)?;
            split_faces.extend(this_split);
        }
        new_faces.extend(split_faces);
    }

    // for every new face - fix up known common problems
    for &f in &new_faces {
        if !face_uv_curves_present(b, f)? {
            create_uv_trim_curves(k, b, f)?;
        }
        if oriented_correctly {
            fix_face_tiny_parameter_space_gaps(k, b, f, ZONE_TOL_3D / 10.0)?;
            fix_trim_loop_order(k, b, f)?;
        } else {
            fix_backwards_outer_loop_on_seam(k, b, f)?;
            fix_face_tiny_parameter_space_gaps(k, b, f, ZONE_TOL_3D / 10.0)?;
            fix_face_loop_orientations(k, b, f)?;
        }
    }

    // all done
    check_faces(k, b, &new_faces, tol_3d, None)?;
    Ok(new_faces)
}

// ---- UV trim curve presence -------------------------------------------------------------

/// `AreUVCurvesPresent(SmLoop*)`: whether every edge use of the loop's (first) loop use
/// has a UV trim curve (its own or its mate's).
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a loop without loop use; [`SolidError::NotFound`]
/// for a dangling id.
pub fn loop_uv_curves_present(b: &Brep, l: LoopId) -> Result<bool> {
    let (lu, _) = lu1::loop_loopuses(b, l)?;
    for eu in lu1::edgeuses(b, lu, None, None)? {
        if eu1::uv_trim_curve(b, eu)?.0.is_none() {
            return Ok(false);
        }
    }
    Ok(true)
}

/// `AreUVCurvesPresent(SmFace*)`: [`loop_uv_curves_present`] for every loop of the face.
///
/// # Errors
///
/// Those of [`fp2::loops`] and [`loop_uv_curves_present`].
pub fn face_uv_curves_present(b: &Brep, f: FaceId) -> Result<bool> {
    for l in fp2::loops(b, f, false, None)? {
        if !loop_uv_curves_present(b, l)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// `CreateUVTrimCurves(SmFace*)`: `SmFace::CreateUVTrimCurves` without tolerance
/// adjustment.
///
/// # Errors
///
/// Those of [`crate::topology::face::p3::create_uv_trim_curves`].
pub fn create_uv_trim_curves(k: &Kernel, b: &mut Brep, f: FaceId) -> Result<()> {
    face_create_uv_trim_curves(k, b, f)
}

/// `ClearUVTrimCurves(SmFace*)`: deletes the UV trim curve of every edge use of every
/// edge of the face.
///
/// # Errors
///
/// Those of [`eu1::set_uv_trim_curve`] and `SmFace::GetEdges` (`topology::face::p4`).
pub fn clear_uv_trim_curves(b: &mut Brep, f: FaceId) -> Result<()> {
    for e in face_edges(b, f)? {
        for eu in crate::topology::edge::edgeuses(b, e, None, None)? {
            // TRUE = delete existing UVTrimCurve
            eu1::set_uv_trim_curve(b, eu, eu1::UvTrimCurveArg::Null, 0.0, true, None)?;
        }
    }
    Ok(())
}

/// `SplitAtSeams(SmFace*)`: when the face has a seam problem, splits it at the seam;
/// returns the new faces.
///
/// # Errors
///
/// [`SolidError::Unported`] (`SmFace::HasSeamProblem`, `topology.face_p4`;
/// `SmFace::SplitAtSeam`, `topology.face_p1`).
pub fn split_at_seams(k: &mut Kernel, b: &mut Brep, f: FaceId) -> Result<Vec<FaceId>> {
    face_split_at_seam_problem(k, b, f)
}

// ---- UV gap repair ----------------------------------------------------------------------

/// The UV trim curve slot an edge use reads (`GetUVTrimCurve`: its own or its mate's).
fn uv_slot(b: &Brep, eu: EdgeuseId) -> Result<Option<EdgeuseId>> {
    let (c, slot) = eu1::uv_trim_curve(b, eu)?;
    Ok(c.and(slot))
}

fn held_curve(b: &Brep, holder: EdgeuseId) -> Result<&Curve> {
    b.edgeuse(holder)?
        .uv_trim_curve
        .as_ref()
        .ok_or_else(|| null("edge use without UV trim curve"))
}

fn held_curve_mut(b: &mut Brep, holder: EdgeuseId) -> Result<&mut Curve> {
    b.edgeuse_mut(holder)?
        .uv_trim_curve
        .as_mut()
        .ok_or_else(|| null("edge use without UV trim curve"))
}

/// The `SmBSplineCurve` of a UV trim curve: the B-spline, or a conic's or line's B-spline part
/// (made on a copy when missing).
fn bspline_of(c: &Curve) -> Result<Cow<'_, BSplineCurve>> {
    match c.kind() {
        CurveKind::BSpline(b) => Ok(Cow::Borrowed(b)),
        CurveKind::Line(l) => l.base_with_nurb(),
        // the other SmBSplineCurve kinds (their constructors make the NURB)
        CurveKind::Ellipse(e) => conic_base(e.base()),
        CurveKind::Hyperbola(h) => conic_base(h.base()),
        CurveKind::Parabola(p) => conic_base(p.base()),
        _ => Err(null("UV trim curve is not a B-spline curve")),
    }
}

/// The B-spline part of a conic UV trim curve. A conic's constructor makes its NURB; one
/// without (its `MakeNurb` failed) is the null `GetOrCreateGwNurbPointer` upstream
/// dereferences.
fn conic_base(base: &BSplineCurve) -> Result<Cow<'_, BSplineCurve>> {
    if base.gw_nurb().is_none() {
        return Err(null("conic UV trim curve without NURB"));
    }
    Ok(Cow::Borrowed(base))
}

/// `SmBSplineCurve::EditEndPoint(point, bEditStart, pdWeight)` of a UV trim curve.
fn edit_end_point(
    c: &mut Curve,
    point: Point3,
    edit_start: bool,
    weight: Option<f64>,
) -> Result<()> {
    match c.kind_mut() {
        CurveKind::BSpline(b) => b.edit_end_point(point, edit_start, weight),
        CurveKind::Line(l) => {
            // MakeNurb (the SmLine override) when missing, then RefreshAnalytics
            if l.base.gw_nurb().is_none() {
                let _ = l.make_nurb();
            }
            l.base.edit_end_point(point, edit_start, weight)?;
            l.refresh_analytics()
        }
        // SmBSplineCurve::EditEndPoint on the base (RefreshAnalytics is the base no-op)
        CurveKind::Ellipse(e) => conic_edit_end_point(e.base_mut(), point, edit_start, weight),
        CurveKind::Hyperbola(h) => conic_edit_end_point(h.base_mut(), point, edit_start, weight),
        CurveKind::Parabola(p) => conic_edit_end_point(p.base_mut(), point, edit_start, weight),
        _ => Err(null("EditEndPoint: UV trim curve is not a B-spline curve")),
    }
}

/// `SmBSplineCurve::EditEndPoint` on a conic's B-spline part (see [`conic_base`]).
fn conic_edit_end_point(
    base: &mut BSplineCurve,
    point: Point3,
    edit_start: bool,
    weight: Option<f64>,
) -> Result<()> {
    conic_base(base)?;
    base.edit_end_point(point, edit_start, weight)
}

/// [`edge_uv_extremes`]: the UV start and end of an edge use and, when they come from
/// its UV trim curve, the curve's end weights.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EdgeUvExtremes {
    /// `rStart`: the edge use's start in UV.
    pub start: Point2,
    /// `rdStartWeight`; `None` when computed from the vertex uses (upstream leaves it
    /// unset).
    pub start_weight: Option<f64>,
    /// `rEnd`: the edge use's end in UV.
    pub end: Point2,
    /// `rdEndWeight`; `None` as [`EdgeUvExtremes::start_weight`].
    pub end_weight: Option<f64>,
}

/// `GetEdgeUVExtremes(pEdgeuse, rStart, rdStartWeight, rEnd, rdEndWeight)`: the natural
/// ends of the edge use's UV trim curve (swapped, with their weights, for an
/// [`OrientType::Opposite`] edge use); without UV trim curve, the UV points of the edge
/// use's and its mate's vertex uses (`ComputeUVPoint(uv, FALSE)`, never swapped).
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a missing vertex use or mate; those of
/// [`vu1::compute_uv_point`] and of the curve's ends.
pub fn edge_uv_extremes(k: &Kernel, b: &mut Brep, eu: EdgeuseId) -> Result<EdgeUvExtremes> {
    // get underlying edgeuse->UVTrimCurve
    let ends = match eu1::uv_trim_curve(b, eu)?.0 {
        Some(c) => Some(c.ends(k)?),
        None => None,
    };
    let Some(ends) = ends else {
        // Don't try to create a uv curve, the topology might not be
        // in good shape (as during read-in).  [B513]
        let vu1_id = eu1::vertexuse(b, eu)?.ok_or_else(|| null("edge use without vertex use"))?;
        let uv1 = vu1::compute_uv_point(k, b, vu1_id, false)?;
        let mate = eu1::mate(b, eu)?.ok_or_else(|| null("edge use without mate"))?;
        let vu2_id = eu1::vertexuse(b, mate)?.ok_or_else(|| null("mate without vertex use"))?;
        let uv2 = vu1::compute_uv_point(k, b, vu2_id, false)?;
        return Ok(EdgeUvExtremes {
            start: uv1,
            start_weight: None,
            end: uv2,
            end_weight: None,
        });
    };

    // get UVTrimCurve natural start/end positions and weights
    let mut start = Point2::new(ends.start.x, ends.start.y);
    let mut end = Point2::new(ends.end.x, ends.end.y);
    let mut start_weight = ends.start_weight;
    let mut end_weight = ends.end_weight;

    // swap ends when Orientation is reversed
    if eu1::orientation(b, eu)? == OrientType::Opposite {
        core::mem::swap(&mut start, &mut end);
        core::mem::swap(&mut start_weight, &mut end_weight);
    }
    Ok(EdgeUvExtremes {
        start,
        start_weight: Some(start_weight),
        end,
        end_weight: Some(end_weight),
    })
}

/// `GetEdgeUVExtremes(pEdgeuse, rStart, rEnd)`: [`edge_uv_extremes`] without weights.
///
/// # Errors
///
/// Those of [`edge_uv_extremes`].
pub fn edge_uv_ends(k: &Kernel, b: &mut Brep, eu: EdgeuseId) -> Result<(Point2, Point2)> {
    let x = edge_uv_extremes(k, b, eu)?;
    Ok((x.start, x.end))
}

/// The edge uses of a loop's (first) loop use.
fn loop_edgeuses(b: &Brep, l: LoopId) -> Result<Vec<EdgeuseId>> {
    let (lu, _) = lu1::loop_loopuses(b, l)?;
    lu1::edgeuses(b, lu, None, None)
}

fn at<T: Copy>(v: &[T], i: usize) -> Result<T> {
    v.get(i).copied().ok_or_else(|| null("index out of range"))
}

/// `FixTrimLoopTinyParameterSpaceGaps(SmLoop*)`: moves the UV ends of consecutive edge
/// uses of the loop onto their mid point where they are less than `2 * tol_2d` apart.
/// Returns whether a curve was edited.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a loop without loop use or a gap to close at an edge
/// use without UV trim curve; those of [`edge_uv_extremes`] and of the edits.
pub fn fix_loop_tiny_parameter_space_gaps(
    k: &Kernel,
    b: &mut Brep,
    l: LoopId,
    tol_2d: f64,
) -> Result<bool> {
    // init output
    let mut repairs_made = false;
    let eus = loop_edgeuses(b, l)?;
    let n = eus.len();

    // for every upward edgeuse
    for ii in 0..n {
        let i0 = if ii == 0 { n - 1 } else { ii - 1 };
        let curr = at(&eus, ii)?;
        let prev = at(&eus, i0)?;

        let p = edge_uv_extremes(k, b, prev)?;
        let c = edge_uv_extremes(k, b, curr)?;

        // Only fix them if they are fairly close to being right anyway.
        let gap = p.end.distance(c.start);
        if gap < 2.0 * tol_2d {
            let target = Vec3::from((p.end + c.start) / 2.0);

            // First edit the previous curve.  We want the end, so we look at the start
            // only if the edge's orientation is reversed.
            let edit_start = eu1::orientation(b, prev)? == OrientType::Opposite;
            let slot =
                uv_slot(b, prev)?.ok_or_else(|| null("previous edge use without UV trim curve"))?;
            let curve = held_curve_mut(b, slot)?;
            if curve.is_rational()? {
                let w = p.end_weight.ok_or_else(|| null("weight"))?;
                edit_end_point(curve, target * w, edit_start, Some(w))?;
            } else {
                edit_end_point(curve, target, edit_start, None)?;
            }

            // Then edit the current curve.
            let edit_start = eu1::orientation(b, curr)? == OrientType::Same;
            let slot =
                uv_slot(b, curr)?.ok_or_else(|| null("current edge use without UV trim curve"))?;
            let curve = held_curve_mut(b, slot)?;
            if curve.is_rational()? {
                let w = c.start_weight.ok_or_else(|| null("weight"))?;
                edit_end_point(curve, target * w, edit_start, Some(w))?;
            } else {
                edit_end_point(curve, target, edit_start, None)?;
            }
            repairs_made = true;
        }
    }
    Ok(repairs_made)
}

/// `FixTrimLoopTinyParameterSpaceGaps(SmFace*)`: [`fix_loop_tiny_parameter_space_gaps`]
/// for every loop of the face; whether any curve was edited.
///
/// # Errors
///
/// Those of [`fp2::loops`] and [`fix_loop_tiny_parameter_space_gaps`].
pub fn fix_face_tiny_parameter_space_gaps(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    tol_2d: f64,
) -> Result<bool> {
    let mut repairs_made = false;
    for l in fp2::loops(b, f, false, None)? {
        if fix_loop_tiny_parameter_space_gaps(k, b, l, tol_2d)? {
            repairs_made = true;
        }
    }
    Ok(repairs_made)
}

/// `EnsureLastEdgeuseUVCorrect`: when some UV trim curve of `edgeuses` is an iso curve on
/// a seam of `surface` and another is not, rotates the list so that the first edge use
/// after the last such other one is first. Returns `rbAllEdgeusesCorrect`: `true` when
/// no curve is on a seam or all are (nothing rotated).
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for an edge use without UV trim curve; those of
/// [`is_iso_curve_on_seam`].
pub fn ensure_last_edgeuse_uv_correct(
    k: &Kernel,
    b: &Brep,
    surface: &Surface,
    edgeuses: &mut [EdgeuseId],
) -> Result<bool> {
    // Try to find an edge which is not an isocurve on a seam.
    let n = edgeuses.len();
    let mut dropped_correctly = n;
    let mut iso_curve_on_seam_present = false;
    for (ii, &eu) in edgeuses.iter().enumerate() {
        let edge = eu1::uv_trim_curve(b, eu)?
            .0
            .ok_or_else(|| null("edge use without UV trim curve"))?;
        if is_iso_curve_on_seam(k, surface, edge)? {
            iso_curve_on_seam_present = true;
        } else {
            dropped_correctly = ii;
        }
        if iso_curve_on_seam_present && dropped_correctly < n {
            break;
        }
    }

    // No iso curve on seam, nothing to worry about!
    if !iso_curve_on_seam_present {
        return Ok(true);
    }

    // All curves are iso on seam, so the orientation is going to be consistent.
    if dropped_correctly == n {
        return Ok(true);
    }

    // RotateArray
    edgeuses.rotate_left(if dropped_correctly + 1 < n {
        dropped_correctly + 1
    } else {
        0
    });
    Ok(false)
}

/// One parameter direction of [`fix_backwards_outer_loop_on_seam`]: `closed[jj]`,
/// `low[jj]`, `high[jj]`, `tolerance[jj]`.
struct SeamDir {
    closed: bool,
    low: f64,
    high: f64,
    tolerance: f64,
}

/// `FixBackwardsOuterLoopOnSeam`: on a closed surface, mirrors across the seam each
/// iso-curve UV trim curve of the face's first (outer) loop that lies on the wrong side
/// of the seam (its start a period away from the previous edge use's end). Returns
/// whether a curve was mirrored.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a face without surface or loops, a loop without loop
/// use, or a curve to mirror that is missing; those of the callees.
pub fn fix_backwards_outer_loop_on_seam(k: &Kernel, b: &mut Brep, f: FaceId) -> Result<bool> {
    let mut repair_made = false;
    let surface = b
        .face(f)?
        .surface
        .clone()
        .ok_or_else(|| null("face without surface"))?;
    let bounds = surface.natural_uv_domain_with_nurb(k)?;
    let closed = [
        surface
            .is_closed(k, &bounds, SurfParamType::U, None, false)?
            .0,
        surface
            .is_closed(k, &bounds, SurfParamType::V, None, false)?
            .0,
    ];
    let [closed_u, closed_v] = closed;
    if !closed_u && !closed_v {
        return Ok(false);
    }
    let (low, high) = (bounds.min(), bounds.max());

    // This is the tolerance that tells us something is wrong.
    let big_tolerance = min(high.x - low.x, high.y - low.y) / 2.0;

    // These are the tolerances we use to check to see if a correction makes sense,
    // with each direction's closure and (swappable) bounds.
    let mut dirs = [
        SeamDir {
            closed: closed[0],
            low: low.x,
            high: high.x,
            tolerance: (high.x - low.x) / 1000.0,
        },
        SeamDir {
            closed: closed[1],
            low: low.y,
            high: high.y,
            tolerance: (high.y - low.y) / 1000.0,
        },
    ];

    // Get the edgeuses on the first (ie outer) loop.
    let loops = fp2::loops(b, f, false, None)?;
    let first = *loops.first().ok_or_else(|| null("face without loops"))?;
    let mut eus = loop_edgeuses(b, first)?;

    // First we try to find an edge which is not an isocurve on a seam.
    if ensure_last_edgeuse_uv_correct(k, b, &surface, &mut eus)? {
        return Ok(false);
    }

    // Now look for gaps caused by incorrect seam curves.
    let n = eus.len();
    for ii in 0..n {
        let previous = if ii == 0 { n - 1 } else { ii - 1 };
        let (_, previous_end) = edge_uv_ends(k, b, at(&eus, previous)?)?;
        let (current_start, current_end) = edge_uv_ends(k, b, at(&eus, ii)?)?;
        let cs = [current_start.x, current_start.y];
        let ce = [current_end.x, current_end.y];

        if previous_end.distance(current_start) > big_tolerance {
            for (jj, d) in dirs.iter_mut().enumerate() {
                let c = cs.get(jj).copied().unwrap_or(0.0);
                let c_end = ce.get(jj).copied().unwrap_or(0.0);
                let tol_j = d.tolerance;
                if d.closed && (c - c_end).abs() < tol_j {
                    if (c - d.high).abs() < tol_j {
                        core::mem::swap(&mut d.low, &mut d.high);
                    }

                    if (c - d.low).abs() < tol_j {
                        let alt_start = if jj == 0 {
                            Point2::new(d.high, current_start.y)
                        } else {
                            Point2::new(current_start.x, d.high)
                        };
                        if previous_end.distance(alt_start) < tol_j {
                            let side = if jj == 0 {
                                SurfParamType::U
                            } else {
                                SurfParamType::V
                            };
                            let slot = uv_slot(b, at(&eus, ii)?)?
                                .ok_or_else(|| null("edge use without UV trim curve"))?;
                            if is_iso_curve_at(held_curve(b, slot)?, side, d.low, tol_j)? {
                                mirror_curve(
                                    k,
                                    held_curve_mut(b, slot)?,
                                    side,
                                    d.low,
                                    d.high,
                                    tol_j,
                                )?;
                                repair_made = true;
                            }
                        }
                    }

                    if d.high < d.low {
                        core::mem::swap(&mut d.low, &mut d.high);
                    }
                }
            }
        }
    }
    Ok(repair_made)
}

// ---- loop orientation and order ---------------------------------------------------------

/// `FixTrimLoopOrientation(pFace, pLoop, bOuterLoop, ..)`: when the loop's orientation
/// is known and not the one wanted (same for the outer loop, opposite for an inner one),
/// flips the face (outer loop) or the loop. Returns whether it reoriented.
///
/// # Errors
///
/// [`SolidError::Unported`] (`SmFace::FlipFaceOrientation`, `topology.face_p1`); those
/// of `SmFace::ComputeLoopOrientation` and
/// [`lu1::flip_loop_orientation`].
pub fn fix_loop_orientation(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    l: LoopId,
    outer_loop: bool,
) -> Result<bool> {
    // Determine if the orientation is correct
    let desired = if outer_loop {
        OrientType::Same
    } else {
        OrientType::Opposite
    };
    let loop_orientation = face_compute_loop_orientation(k, b, f, l)?;
    if loop_orientation != desired && loop_orientation != OrientType::Unknown {
        if outer_loop {
            face_flip_face_orientation(b, f)?;
        } else {
            lu1::flip_loop_orientation(b, l)?;
        }
        return Ok(true);
    }
    Ok(false)
}

/// `FixTrimLoopOrientation(pFace, &count)`: [`fix_loop_orientation`] for every loop of
/// the face, the first as outer loop; the number reoriented.
///
/// # Errors
///
/// Those of [`fp2::loops`] and [`fix_loop_orientation`].
pub fn fix_face_loop_orientations(k: &Kernel, b: &mut Brep, f: FaceId) -> Result<usize> {
    let mut reoriented = 0;
    let loops = fp2::loops(b, f, false, None)?;
    for (ii, &l) in loops.iter().enumerate() {
        if fix_loop_orientation(k, b, f, l, ii == 0)? {
            reoriented += 1;
        }
    }
    Ok(reoriented)
}

/// [`fix_loop_orientation`] whose status upstream ignores: its `rbLoopReoriented`,
/// `false` when it failed (set before the failing call); an unported callee still
/// propagates.
fn fix_loop_orientation_ignored(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    l: LoopId,
    outer_loop: bool,
) -> Result<bool> {
    match fix_loop_orientation(k, b, f, l, outer_loop) {
        Ok(r) => Ok(r),
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Err(_) => Ok(false),
    }
}

/// `SmOwningTopology::Remove` then `PreInsert` of a loop use in its face use's list:
/// moves it to the head.
fn move_loopuse_first(
    b: &mut Brep,
    fu: crate::topology::FaceuseId,
    lu: crate::topology::LoopuseId,
) -> Result<()> {
    let list = &mut b.faceuse_mut(fu)?.loopuses;
    let pos = list.iter().position(|&x| x == lu).ok_or_else(|| {
        failure(TopologyFailure::Defect {
            why: "the loop use is not in its face use's list, though the face use is read \
                  from the loop use",
        })
    })?;
    list.remove(pos);
    list.insert(0, lu);
    Ok(())
}

/// (not upstream) Makes `l` its face's first loop: its two loop uses go to the head of their
/// face uses' lists, as [`fix_trim_loop_order`] moves the outer loop, and the face's loop list
/// follows. Nothing else changes.
///
/// # Errors
///
/// `SM_ERR_NULL_POINTER` for a loop without both loop uses or a loop use without face use;
/// those of the topology reads.
pub(crate) fn put_loop_first(b: &mut Brep, l: LoopId) -> Result<()> {
    let (lu_a, lu_b) = lu1::loop_loopuses(b, l)?;
    let lu_b = lu_b.ok_or_else(|| null("loop without second loop use"))?;
    for lu in [lu_a, lu_b] {
        let fu = b
            .loopuse(lu)?
            .faceuse
            .ok_or_else(|| broken_link(LU_NO_FU))?;
        move_loopuse_first(b, fu, lu)?;
    }
    let f = b.loop_(l)?.face;
    let loops = &mut b.face_mut(f)?.loops;
    if loops.contains(&l) {
        let rest = std::mem::take(loops);
        *loops = std::iter::once(l)
            .chain(rest.into_iter().filter(|&x| x != l))
            .collect();
    }
    Ok(())
}

/// Why a loop use of a face's loop has no face use.
const LU_NO_FU: &str = "a loop use of the face's loop has no face use, though a face's loop \
                        uses sit in its face uses";

/// `FixTrimLoopOrder`: takes the loop whose UV trim curves have the largest bounding box
/// (by squared diagonal) as the outer loop, orients it as outer and the others as inner
/// when their orientation shows the opposite, moves its loop uses to the head of their
/// face uses' lists and labels the loop uses (outer: same, others: opposite). Returns
/// `rbLoopsReordered` as upstream leaves it (the last orientation fix's flag when one
/// ran, else whether the outer loop was not first).
///
/// # Errors
///
/// `SM_ERR` for a face without loops; [`SolidError::InvalidInput`] for an edge without
/// UV trim curve on the face's surface (upstream dereferences it); `SM_ERR_NULL_POINTER`
/// for a loop use without face use; those of the callees
/// (`SmFace::ComputeLoopOrientation`, `topology.face_p3`).
pub fn fix_trim_loop_order(k: &Kernel, b: &mut Brep, f: FaceId) -> Result<bool> {
    let mut loops_reordered = false;

    // Get the loops
    let loops = fp2::loops(b, f, false, None)?;
    if loops.is_empty() {
        return Err(failure(TopologyFailure::FaceWithoutLoops)); // no loops at all
    }

    // Find the outer loop
    let mut outer_index: Option<usize> = None;
    let mut size_max = -1.0;
    let mut inners: Vec<usize> = Vec::new();
    for (ii, &l) in loops.iter().enumerate() {
        // find the 2d size of the loop and save the largest size
        let mut uv_box = Extent3d::new();
        for (jj, e) in lu1::loop_edges(b, l)?.into_iter().enumerate() {
            let e = e.ok_or_else(|| null("loop edge use without edge"))?;
            let holder = crate::topology::edge::uv_trim_curve_of_surface(k, b, e, Some(f))?
                .ok_or_else(|| null("edge without UV trim curve on the face's surface"))?;
            let crv = eu1::uv_trim_curve(b, holder)?
                .0
                .ok_or_else(|| null("edge without UV trim curve on the face's surface"))?;

            // get curve's UV bounding box
            let crv_box = crv
                .calculate_bounding_box(
                    k,
                    &crv.natural_interval(),
                    BoundingBoxRequest {
                        normal: true,
                        pseudo: false,
                        polar: false,
                    },
                    true,
                )?
                .normal
                .unwrap_or_default();

            // get union of all curve bounding boxes
            uv_box = if jj == 0 {
                crv_box
            } else {
                crv_box.union(&uv_box)
            };
        }

        let size = uv_box.size().length_squared();
        match outer_index {
            None => {
                // first "outer' candidate, save size and index
                size_max = size;
                outer_index = Some(ii);
            }
            Some(prev) if size > size_max => {
                // save the new best, put previous on inners list
                size_max = size;
                inners.push(prev);
                outer_index = Some(ii);
            }
            Some(_) => inners.push(ii), // not big enough ..add this to inners list
        }
    }

    // set direction of the outer loop
    let outer_index = outer_index.ok_or_else(|| null("no outer loop"))?;
    let outer_loop = at(&loops, outer_index)?;

    // if outer is not the first
    if outer_index != 0 {
        loops_reordered = true;
    }

    if face_compute_loop_orientation(k, b, f, outer_loop)? == OrientType::Opposite {
        loops_reordered = fix_loop_orientation_ignored(k, b, f, outer_loop, true)?;
    }

    // set direction of the inner loops
    for &kk in &inners {
        let inner_loop = at(&loops, kk)?;
        if face_compute_loop_orientation(k, b, f, inner_loop)? == OrientType::Same {
            loops_reordered = fix_loop_orientation_ignored(k, b, f, inner_loop, false)?;
        }
    }

    // Move outer to the first position
    let (lu_a, lu_b) = lu1::loop_loopuses(b, outer_loop)?;
    let lu_b = lu_b.ok_or_else(|| null("loop without second loop use"))?;
    let fu_a = b
        .loopuse(lu_a)?
        .faceuse
        .ok_or_else(|| broken_link(LU_NO_FU))?;
    let fu_b = b
        .loopuse(lu_b)?
        .faceuse
        .ok_or_else(|| broken_link(LU_NO_FU))?;
    move_loopuse_first(b, fu_a, lu_a)?;
    move_loopuse_first(b, fu_b, lu_b)?;

    // First set them all to inner loops
    for &l in &loops {
        let (x, y) = lu1::loop_loopuses(b, l)?;
        let y = y.ok_or_else(|| null("loop without second loop use"))?;
        lu1::set_orientation(b, x, OrientType::Opposite)?;
        lu1::set_orientation(b, y, OrientType::Opposite)?;
    }

    // Then set the outer loop
    lu1::set_orientation(b, lu_a, OrientType::Same)?;
    lu1::set_orientation(b, lu_b, OrientType::Same)?;
    Ok(loops_reordered)
}

// ---- planar loops of 3D curves ------------------------------------------------------------

/// [`order_curves_into_loops`]' outputs.
#[derive(Debug, Clone, PartialEq)]
pub struct OrderedLoops {
    /// `rsOrderedCurves`: indices of the input curves in loop order.
    pub ordered: Vec<usize>,
    /// `rsLoopCounts`: the number of curves in each loop.
    pub loop_counts: Vec<usize>,
    /// `rsOrients`: each ordered curve's orientation in its loop.
    pub orients: Vec<OrientType>,
    /// `rsPlanePoint`: the average of the loop points.
    pub plane_point: Point3,
    /// `rsPlaneNormal`: the unit plane normal.
    pub plane_normal: Vec3,
    /// `rsCurvesBBox`: the bounding box of all curves.
    pub curves_box: Extent3d,
    /// `false` when a loop was open or compound, ended away from its first curve's
    /// start point, or a single curve was not closed (upstream's tentative
    /// `sRet = SM_ERR`).
    pub closed: bool,
    /// `false` when a curve was found off the plane (upstream returns `SM_ERR` there).
    pub on_plane: bool,
}

impl OrderedLoops {
    /// Upstream's return status: `SM_ERR` unless [`OrderedLoops::closed`] and
    /// [`OrderedLoops::on_plane`].
    ///
    /// # Errors
    ///
    /// `SM_ERR` as described.
    pub fn status(&self) -> Result<()> {
        if self.closed && self.on_plane {
            Ok(())
        } else {
            Err(failure(TopologyFailure::LoopsNotClosedOrPlanar {
                closed: self.closed,
                on_plane: self.on_plane,
            }))
        }
    }
}

fn eval_point(k: &Kernel, c: &Curve, t: f64) -> Result<Point3> {
    c.evaluate_point(k, t)
}

/// Whether `c` is collapsed to `p`: the curve has a certified bounding box
/// ([`Curve::certified_bounding_box`], which contains the curve) and the sphere enclosing
/// that box lies in the ball of radius `tol` about `p`. A curve without a certified box,
/// or a closed curve through `p` with any extent beyond `tol`, is not.
///
/// # Errors
///
/// Those of [`Curve::certified_bounding_box`].
fn curve_within(k: &Kernel, c: &Curve, p: Point3, tol: f64) -> Result<bool> {
    let Some(ext) = c.certified_bounding_box(k, &c.natural_interval())? else {
        return Ok(false);
    };
    let sphere = ext.sphere_bound();
    Ok(sphere.center.distance(p) + sphere.radius <= tol)
}

/// Minimum curve count at which [`order_curves_into_loops`] builds a call-local 3D
/// [`SpatialIndex`](crate::topology::brep::validation::spatial::SpatialIndex) over curve
/// endpoints to avoid O(N²) endpoint scans on perforated plates and dense loop sets.
const ORDER_CURVES_SPATIAL_THRESHOLD: usize = 32;

/// Widens a finite tolerance by four ULPs so axis-aligned `SpatialIndex` culling is a
/// strict superset of Euclidean `< tol` / `<= tol` tests despite subtraction, squaring,
/// or square-root rounding. Tolerances below `1e-150` (where `dx * dx` can underflow to
/// subnormal/zero while `|dx| > tol`) or non-finite tolerances return `f64::INFINITY`,
/// causing `SpatialIndex::near_point` to fall back to scanning every ordinal in order.
fn spatial_query_tol(tol: f64) -> f64 {
    if tol.is_finite() && tol >= 1e-150 {
        let mut q = tol;
        for _ in 0..4 {
            q = crate::geom::certified::next_up(q);
        }
        q
    } else {
        f64::INFINITY
    }
}

/// [`find_first_point_within_tol_to_pnt`] accelerated with a call-local 3D
/// [`SpatialIndex`](crate::topology::brep::validation::spatial::SpatialIndex) over
/// `points`: returns `Some(index)` iff a point other than `target` lies strictly within
/// `tolerance` of `points[target]`, matching [`find_first_point_within_tol_to_pnt`]'s
/// `found` and `index` bit-for-bit (including ascending tie-breaking and non-finite /
/// extreme-tolerance fallbacks).
fn find_first_point_within_tol_indexed(
    points: &[Point3],
    target: usize,
    tolerance: f64,
    point_index: Option<&crate::topology::brep::validation::spatial::SpatialIndex>,
) -> Result<Option<usize>> {
    let Some(index) = point_index else {
        let m = find_first_point_within_tol_to_pnt(points, target, tolerance)?;
        return Ok(m.found.then_some(m.index));
    };
    let pt = *points.get(target).ok_or(SolidError::InvalidInput {
        operation: "geom::tools::find_first_point_within_tol_to_pnt",
        reason: "target index outside the point array",
    })?;
    if ![pt.x, pt.y, pt.z, tolerance].iter().all(|x| x.is_finite())
        || !(1e-150..=1e49).contains(&tolerance)
    {
        let m = find_first_point_within_tol_to_pnt(points, target, tolerance)?;
        return Ok(m.found.then_some(m.index));
    }
    let candidates = index.near_point(pt, spatial_query_tol(tolerance));
    let mut closest = crate::math::BIG_DOUBLE;
    let mut found_idx = 0usize;
    for i in candidates {
        if i == target {
            continue;
        }
        let Some(&curr) = points.get(i) else {
            continue;
        };
        let len_sq = (curr - pt).length_squared();
        if closest > len_sq {
            closest = len_sq;
            found_idx = i;
        }
    }
    let closest = crate::geom::vector3d::sqrt(closest);
    Ok((closest < tolerance).then_some(found_idx))
}

/// Not upstream (WR-591, the fork's `sm_NextRoundTheVertex`, tangency-labs/smlib
/// 9209e76): the curve end a loop goes on from at a vertex where several curve ends
/// meet. `arrive` is the end the loop arrives by (`2i` the start of curve `i`, `2i + 1`
/// its end), `close` the start of the loop's first curve, `found` the nearest end to
/// `arrive`. The ends at that vertex (within `tol_3d` of `found`) that the loop can go
/// on from are those of curves it has not used, and `close`; a curve that lies wholly within
/// `tol_3d` of the vertex (collapsed there) offers only the end nearer to `arrive`
/// (tie-breaking to its start, #17033), and ends lying strictly closer to that collapsed
/// curve's far end than to `arrive` (or, right after traversing a collapsed curve, closer to
/// its start than to `arrive`) are deferred so the loop walks through the collapsed step
/// instead of skipping it and stranding it as a zero-normal single-curve loop (#25850). A
/// closed curve through the vertex offers both ends. Of the remaining ends it takes the one
/// whose leaving tangent comes next round the vertex from the arriving curve's,
/// counterclockwise about `turn_normal` (unit, one for all the vertices of a call, from
/// `loops_turn_normal`; zero where the curves lie on one line; tangency-labs/smlib
/// b0ee3f9), ends leaving tangent to each other in the order they bend, and an end leaving
/// along the arriving curve right after it or a full turn on, as it bends off it (a circle
/// the loop runs round from the point it touches a side at, run the way that keeps it a
/// hole), so the loop never crosses itself there. Returns the end to go on from.
///
/// # Errors
///
/// `SM_ERR` for a zero tangent at an end there; those of the curve evaluations.
#[allow(clippy::too_many_arguments)]
fn next_round_the_vertex(
    k: &Kernel,
    curves: &[Curve],
    ends: &[Point3],
    seen: &[bool],
    turn_normal: Vec3,
    arrive: usize,
    close: usize,
    tol_3d: f64,
    found: usize,
    point_index: Option<&crate::topology::brep::validation::spatial::SpatialIndex>,
) -> Result<usize> {
    // the ends there the loop can go on from
    let arrive_pt = at(ends, arrive)?;
    let found_pt = at(ends, found)?;
    let mut candidates = Vec::new();
    // Each unseen collapsed curve at this vertex records `(curve_index, near_pt, far_pt)` when
    // its nearer end to `arrive_pt` is strictly closer to `arrive_pt` than its farther end.
    let mut collapsed_ahead: Vec<(usize, Point3, Point3)> = Vec::new();
    let mut visit_candidate = |ii: usize| -> Result<()> {
        let end = at(ends, ii)?;
        if ii == arrive || end.distance(found_pt) > tol_3d {
            return Ok(());
        }
        let curve_idx = ii / 2;
        if at(seen, curve_idx)? && ii != close {
            return Ok(());
        }
        // A curve collapsed to this vertex (all of it within `tol_3d` of `found_pt`) offers
        // only the end nearer to `arrive_pt` (tie-breaking to its start, #17033), so it runs
        // forwards from `arrive_pt` rather than backwards. A closed curve through the vertex
        // has both ends there too but is not collapsed: both its ends stay candidates.
        let mate = ii ^ 1;
        let mate_pt = at(ends, mate)?;
        if !at(seen, curve_idx)?
            && mate_pt.distance(found_pt) <= tol_3d
            && curve_within(
                k,
                curves.get(curve_idx).ok_or_else(|| null("curve index"))?,
                found_pt,
                tol_3d,
            )?
        {
            let d_this = end.distance(arrive_pt);
            let d_mate = mate_pt.distance(arrive_pt);
            let is_far_end = if ii & 1 == 1 {
                d_mate <= d_this
            } else {
                d_mate < d_this
            };
            if is_far_end {
                return Ok(());
            }
            if d_this < d_mate {
                collapsed_ahead.push((curve_idx, end, mate_pt));
            }
        }
        candidates.push(ii);
        Ok(())
    };
    if let Some(index) = point_index {
        for ii in index.near_point(found_pt, spatial_query_tol(tol_3d)) {
            visit_candidate(ii)?;
        }
    } else {
        for ii in 0..ends.len() {
            visit_candidate(ii)?;
        }
    }
    if candidates.len() >= 2 {
        // Do not jump past an unseen collapsed curve onto an end sitting at its far side:
        // skipping a sub-tolerance step strands it as a zero-normal single-curve loop (#25850).
        // The collapsed curve whose near end minimizes `near_pt.distance(arrive_pt)` can never
        // satisfy `near_pt_other.distance(arrive_pt) < d_arr`, so `filtered` is always non-empty.
        if !collapsed_ahead.is_empty() {
            let mut filtered = Vec::new();
            for &cand in &candidates {
                let pt = at(ends, cand)?;
                let d_arr = pt.distance(arrive_pt);
                let behind_collapsed = collapsed_ahead.iter().any(|&(ci, near_pt, far_pt)| {
                    cand >> 1 != ci
                        && pt.distance(far_pt) < d_arr
                        && near_pt.distance(arrive_pt) < d_arr
                });
                if !behind_collapsed {
                    filtered.push(cand);
                }
            }
            candidates = filtered;
        }
        // Right after traversing a collapsed curve, do not jump back across it (including
        // prematurely closing onto its own start `close`) when a continuation sits at `arrive_pt`.
        // `filtered` is empty only when every remaining candidate sits back at `prev_pt` (such as
        // a 1-curve collapsed loop closing onto `close`, or an open dead-end), in which case
        // keeping `candidates` lets `order_curves_into_loops` report the open/zero-normal loop.
        let arrive_curve = arrive >> 1;
        let prev_pt = at(ends, arrive ^ 1)?;
        if prev_pt.distance(found_pt) <= tol_3d
            && curve_within(
                k,
                curves
                    .get(arrive_curve)
                    .ok_or_else(|| null("curve index"))?,
                found_pt,
                tol_3d,
            )?
        {
            let mut filtered = Vec::new();
            for &cand in &candidates {
                let pt = at(ends, cand)?;
                if pt.distance(arrive_pt) <= pt.distance(prev_pt) {
                    filtered.push(cand);
                }
            }
            if !filtered.is_empty() {
                candidates = filtered;
            }
        }
    }
    if candidates.len() < 2 {
        return Ok(candidates.first().copied().unwrap_or(found));
    }

    // a curve end's tangent and second derivative as the loop runs it away from the
    // vertex (the arriving curve's too, run backwards from the vertex)
    let leaving = |end: usize| -> Result<(Vec3, Vec3)> {
        let c = curves.get(end / 2).ok_or_else(|| null("curve index"))?;
        let ivl = c.natural_interval();
        let at_start = end % 2 == 0;
        let d = c.evaluate(
            k,
            if at_start { ivl.min() } else { ivl.max() },
            2,
            at_start,
            true,
        )?;
        let d1 = at(&d, 1)?;
        let tangent = if at_start { d1 } else { -1.0 * d1 };
        Ok((tangent, at(&d, 2)?))
    };
    let (back_ray, back_acc) = leaving(arrive)?;
    if back_ray.length() <= 0.0 {
        return Err(failure(TopologyFailure::CurveEndWithoutTangent));
    }
    let back = back_ray / back_ray.length();

    let mut rays = Vec::new();
    let mut accs = Vec::new();
    for &end in &candidates {
        let (ray, acc) = leaving(end)?;
        if ray.length() <= 0.0 {
            return Err(failure(TopologyFailure::CurveEndWithoutTangent));
        }
        rays.push(ray);
        accs.push(acc);
    }

    if turn_normal.length() <= 0.0 {
        // every curve on one line: they cannot touch from two sides
        return Ok(found);
    }
    let normal = turn_normal;
    let bending = |ray: Vec3, acc: Vec3| {
        let speed = ray.length();
        normal.dot(ray.cross(acc)) / (speed * speed * speed)
    };
    let back_bend = bending(back_ray, back_acc);

    // each ray's angle round the vertex from the arriving one, [0, 2 pi], and for rays
    // leaving along one line, its bending towards larger angles (curvature about the
    // normal)
    let two_pi = 2.0 * PI;
    let mut best = 0;
    let mut best_angle = 0.0;
    let mut best_bend = 0.0;
    for (ii, (ray, acc)) in rays.iter().zip(&accs).enumerate() {
        let r = *ray / ray.length();
        let mut angle = det::atan2(normal.dot(back.cross(r)), back.dot(r));
        if angle <= 0.0 {
            angle += two_pi;
        }
        let bend = bending(*ray, *acc);
        // a ray leaving along the arriving curve (a circle the loop runs round from the
        // point it touches a line at) comes first when it bends off that curve towards
        // larger angles, and a full turn on when it bends off towards smaller ones
        if angle < EFF_ZERO_SQRT || angle > two_pi - EFF_ZERO_SQRT {
            if bend > back_bend {
                angle = 0.0;
            } else if bend < back_bend {
                angle = two_pi;
            }
        }
        if ii == 0
            || angle < best_angle - EFF_ZERO_SQRT
            || (angle < best_angle + EFF_ZERO_SQRT && bend < best_bend)
        {
            best = ii;
            best_angle = angle;
            best_bend = bend;
        }
    }
    at(&candidates, best)
}

/// Not upstream (WR-591, the fork's turn normal in `OrderCurvesIntoLoops`,
/// tangency-labs/smlib b0ee3f9): the unit normal [`next_round_the_vertex`] turns about,
/// one for the whole list so the way a loop goes on at a vertex does not depend on the
/// order of the ends there. Each curve's samples `p_k` (at quarters of its natural
/// interval) about the curves' centre `c` add `(p_k - c) x (p_k+1 - c)`: over closed
/// loops twice the sum of their area vectors, whatever the list's order. Each term is
/// square to the curves' plane, so the terms each taken the way of the largest give
/// the plane even where the areas cancel; the normal is turned against the loops'
/// area (a loop turns clockwise about it, keeping round the region its curves bound),
/// so loops touching from outside each other close apart. Zero when every term is.
///
/// # Errors
///
/// Those of the curve evaluations.
fn loops_turn_normal(k: &Kernel, curves: &[Curve], center: Point3) -> Result<Vec3> {
    let mut terms = Vec::new();
    let mut area = Vec3::new(0.0, 0.0, 0.0);
    let mut largest = Vec3::new(0.0, 0.0, 0.0);
    for c in curves {
        let iv = c.natural_interval();
        let mut prev = eval_point(k, c, iv.min())?;
        for jj in 1..=4 {
            let pt = eval_point(k, c, iv.evaluate(0.25 * f64::from(jj)))?;
            let term = (prev - center).cross(pt - center);
            terms.push(term);
            area += term;
            if term.length() > largest.length() {
                largest = term;
            }
            prev = pt;
        }
    }
    let mut plane = Vec3::new(0.0, 0.0, 0.0);
    for term in &terms {
        plane += if term.dot(largest) < 0.0 {
            -1.0 * *term
        } else {
            *term
        };
    }
    let plane_len = plane.length();
    let mut normal = Vec3::new(0.0, 0.0, 0.0);
    if plane_len > 0.0 {
        normal = plane / plane_len;
        if area.dot(normal) > EFF_ZERO_SQRT * plane_len {
            normal = -1.0 * normal;
        }
    }
    Ok(normal)
}

/// `OrderCurvesIntoLoops`: orders `curves` into closed loops by matching their end
/// points (within `max(tol_3d, radius/1000)` of the curves' bounding sphere), computes the
/// plane through all loops (average loop point, unit normal from the loops' polygons)
/// and tests every curve against it (within `1000 * tol_3d`).
///
/// # Errors
///
/// `SM_ERR_INVALID_INPUT` when a loop or the summed normal does not unitize; those of
/// the curve evaluations, bounding boxes, the point search and the plane test.
#[allow(clippy::too_many_lines)]
pub fn order_curves_into_loops(k: &Kernel, curves: &[Curve], tol_3d: f64) -> Result<OrderedLoops> {
    // init outputs
    let mut out = OrderedLoops {
        ordered: Vec::new(),
        loop_counts: Vec::new(),
        orients: Vec::new(),
        plane_point: Point3::new(0.0, 0.0, 0.0),
        plane_normal: Vec3::new(0.0, 0.0, 0.0),
        curves_box: Extent3d::new(),
        closed: true,
        on_plane: true,
    };

    let n_curves = curves.len();
    let mut vertex_points: Vec<Point3> = Vec::new();
    let mut seen = vec![false; n_curves];

    // for every input curve - build sVertexPoints list and rsCurveBBox
    for (ii, c) in curves.iter().enumerate() {
        let iv = c.natural_interval();

        // Degenerate curves are only signalled (SE): the status is ignored
        crate::error::ignore_status(c.is_degenerate(k, crate::math::EFF_ZERO, None))?;

        // curve start/end points
        let start = eval_point(k, c, iv.min())?;
        let end = eval_point(k, c, iv.max())?;

        // when endPoints are within tol - degenerate check (signalled only)
        if start.distance(end) < 2.0 * tol_3d {
            crate::error::ignore_status(c.approximate_length(k, &iv, 5, false))?;
        }

        // build sVertexPoints list
        vertex_points.push(start);
        vertex_points.push(end);

        // accumulate bounding box for all curves
        let ext = c
            .calculate_bounding_box(
                k,
                &iv,
                BoundingBoxRequest {
                    normal: true,
                    pseudo: false,
                    polar: false,
                },
                true,
            )?
            .normal
            .unwrap_or_default();
        out.curves_box = if ii == 0 {
            ext
        } else {
            ext.union(&out.curves_box)
        };
    }

    // curve bounding box size scale
    let face_radius = out.curves_box.sphere_bound().radius;
    let feature_size = face_radius / 1000.0;

    // Not upstream (WR-591; tangency-labs/smlib b0ee3f9): the normal the loops turn
    // about where several curve ends meet, one for the whole call
    let turn_normal = loops_turn_normal(k, curves, out.curves_box.sphere_bound().center)?;
    let point_index = (n_curves >= ORDER_CURVES_SPATIAL_THRESHOLD).then(|| {
        crate::topology::brep::validation::spatial::SpatialIndex::new(
            vertex_points.iter().map(|&p| Some(Extent3d::from_point(p))),
        )
    });

    let mut plane_base_count: usize = 0;
    // Not upstream (solidcore#3659): the loops' area vectors summed, and the sum of
    // `|p1 - b| |p2 - b|` over their terms, the scale of the sum's rounding (below)
    let mut area_sum = Vec3::new(0.0, 0.0, 0.0);
    let mut area_scale = 0.0_f64;

    // start-next-loop while block: find a curve not yet used in a loop
    while let Some(first) = seen.iter().position(|&s| !s) {
        let mut curve_index = first;
        let mut loop_points: Vec<Point3> = Vec::new();
        let mut orient = OrientType::Same;
        let mut loop_edges: usize = 0;
        let first_curve_index = curve_index;
        let mut loop_closed = true;

        // build-this-loop while block
        loop {
            let c = curves.get(curve_index).ok_or_else(|| null("curve index"))?;
            out.orients.push(orient);
            out.ordered.push(curve_index);
            loop_edges += 1;
            if let Some(s) = seen.get_mut(curve_index) {
                *s = true;
            }

            let start = at(&vertex_points, 2 * curve_index)?;
            let end = at(&vertex_points, 2 * curve_index + 1)?;

            let ivl = c.natural_interval();
            let end_pt_gap = start.distance(end);
            let single_curve_loop = end_pt_gap < tol_3d;

            // first loop curve is not closed
            if n_curves == 1 && !single_curve_loop {
                out.closed = false;
                loop_closed = false;
            }

            // Get 3 distinct points for the plane computation
            let (pt1, pt2, pt3) = if single_curve_loop {
                (
                    start,
                    eval_point(k, c, ivl.evaluate(0.3))?,
                    eval_point(k, c, ivl.evaluate(0.6))?,
                )
            } else {
                (start, eval_point(k, c, ivl.evaluate(0.5))?, end)
            };

            // Registering the 3 loop points in the correct order
            if orient == OrientType::Same {
                loop_points.extend([pt1, pt2, pt2, pt3]);
                if single_curve_loop {
                    loop_points.extend([pt3, pt1]);
                }
            } else {
                loop_points.extend([pt3, pt2, pt2, pt1]);
                if single_curve_loop {
                    loop_points.extend([pt1, pt3]);
                }
            }

            // find unique matching curve-end point within tol.
            let target = if orient == OrientType::Same {
                2 * curve_index + 1
            } else {
                2 * curve_index
            };
            let Some(matched_index) = find_first_point_within_tol_indexed(
                &vertex_points,
                target,
                if tol_3d > feature_size {
                    tol_3d
                } else {
                    feature_size
                },
                point_index.as_ref(),
            )?
            else {
                // abnormal exit: open loop (no matches) or compound loop
                out.closed = false;
                loop_closed = false;
                break;
            };

            // Not upstream (WR-591): where more curve ends meet at this vertex (loops
            // touching there), the loop goes on along the curve next round the vertex
            // from the one it arrives by, so it never crosses itself
            let found_index = next_round_the_vertex(
                k,
                curves,
                &vertex_points,
                &seen,
                turn_normal,
                target,
                2 * first_curve_index,
                tol_3d,
                matched_index,
                point_index.as_ref(),
            )?;

            // Matching Curve index and seen status
            let next_index = if found_index % 2 == 0 {
                found_index / 2
            } else {
                (found_index - 1) / 2
            };

            // expected exit: closed loop
            if at(&seen, next_index)? {
                // a closed loop ends at its first curve's start point; ending on another
                // seen curve (e.g. the start of a closed curve in the chain) leaves it open
                let loop_end_pt = if orient == OrientType::Same {
                    end
                } else {
                    start
                };
                let loop_tol = if tol_3d > feature_size {
                    tol_3d
                } else {
                    feature_size
                };
                if loop_end_pt.distance(at(&vertex_points, 2 * first_curve_index)?) >= loop_tol {
                    out.closed = false;
                    loop_closed = false;
                }
                break;
            }

            // Preparing for next iter
            orient = if found_index % 2 == 0 {
                OrientType::Same
            } else {
                OrientType::Opposite
            };
            curve_index = next_index;
        }

        // set output
        out.loop_counts.push(loop_edges);

        // for every current-loop point pair - gather loop point sum and the normal sum
        // Not upstream (solidcore#3659): beside upstream's Newell sum about the origin,
        // `loop_area` sums `(p1 - b) x (p2 - b)` about the loop's first point `b`. Over
        // the closed polygon of the loop's chords both are twice its area vector. Where
        // consecutive curve ends meet only within the matching tolerance (the larger of
        // the tolerance and a thousandth of the curves' size), the sum about the origin
        // lacks the term of each such gap, as large as the gap times its distance from
        // the origin (on the plane `z = c`, x is off by `2 c` times a gap in y); about
        // `b` every term of points in one plane is square to it, whatever the gaps and
        // wherever the plane lies. (`loops_turn_normal` sums a like vector, but over
        // all the curves at once, each term taken the way of the largest; the plane
        // needs each loop's own vector, taken the way of the loops before it.)
        let base = at(&loop_points, 0)?;
        let mut loop_normal = Vec3::new(0.0, 0.0, 0.0);
        let mut loop_area = Vec3::new(0.0, 0.0, 0.0);
        let mut loop_area_scale = 0.0_f64;
        let mut newell_scale = 0.0_f64;
        let mut loop_pairs: usize = 0;
        let mut jj = 0;
        while jj < loop_points.len() {
            let p1 = at(&loop_points, jj)?;
            let p2 = at(&loop_points, jj + 1)?;
            loop_normal = Vec3::new(
                loop_normal.x + (p1.y - p2.y) * (p1.z + p2.z),
                loop_normal.y + (p1.z - p2.z) * (p1.x + p2.x),
                loop_normal.z + (p1.x - p2.x) * (p1.y + p2.y),
            );
            let (ax, ay, az) = (
                p1.x.abs() + p2.x.abs(),
                p1.y.abs() + p2.y.abs(),
                p1.z.abs() + p2.z.abs(),
            );
            newell_scale += ay * az + az * ax + ax * ay;
            let (d1, d2) = (p1 - base, p2 - base);
            loop_area += d1.cross(d2);
            loop_area_scale += d1.length() * d2.length();
            out.plane_point += p1;
            plane_base_count += 1;
            loop_pairs += 1;
            jj += 2;
        }
        area_scale += loop_area_scale;
        // Not upstream (#32151): choose a closed loop's normal once from its chord area
        // certificate and upstream's origin-dependent Newell sum. The chord area vector
        // about `base` is invariant under translation; upstream's Newell unit normal is
        // kept bit-for-bit when its Higham rounding bound certifies accuracy across
        // `face_radius` and agrees with `area_unit` within the combined unit-vector
        // perturbation bound. Otherwise a closed loop uses `area_unit`, including when
        // Newell tilts off-plane or cancels to zero across a sub-tolerance gap. Open
        // chains keep upstream's normal/refusal because `loop_area` implicitly closes
        // back to `base`; degenerate closed loops without a certified area keep it too.
        let area_normal = if loop_closed {
            let loop_rounding =
                3.0_f64.sqrt() * crate::nurbs::math::gamma(loop_pairs + 5) * loop_area_scale;
            match loop_area.length_and_unit() {
                Some((length, n)) if loop_rounding.is_finite() && length > 2.0 * loop_rounding => {
                    Some((length, n, loop_rounding))
                }
                _ => None,
            }
        } else {
            None
        };
        let loop_normal = if let Some((area_len, area_unit, area_rounding)) = area_normal {
            // L1 sum of the component-wise Higham rounding bounds `(ay*az, az*ax, ax*ay)`
            // bounds the Euclidean norm without squaring overflow.
            let newell_rounding = crate::nurbs::math::gamma(loop_pairs + 3) * newell_scale;
            let keep_newell = match (loop_normal.unitize(), loop_normal.length_and_unit()) {
                (Ok(n), Some((newell_len, _)))
                    if newell_rounding.is_finite()
                        && newell_len.is_finite()
                        && newell_len > 2.0 * newell_rounding
                        && 2.0 * newell_rounding * face_radius < newell_len * tol_3d
                        && n.dot(area_unit) > 0.0
                        && n.cross(area_unit).length()
                            <= 2.0 * (newell_rounding / newell_len + area_rounding / area_len) =>
                {
                    Some(n)
                }
                _ => None,
            };
            keep_newell.unwrap_or(area_unit)
        } else {
            loop_normal.unitize().map_err(|_| {
                failure_with_status(TopologyFailure::LoopWithoutNormal, SM_ERR_INVALID_INPUT)
            })?
        };

        // Update the plane data for all loops
        // Not upstream (solidcore#3659): `area_sum` sums the loops' `loop_area`
        // vectors, each taken the way of the sum so far (used below)
        if out.loop_counts.len() == 1 {
            out.plane_normal = loop_normal;
            area_sum = loop_area;
        } else {
            let discr = out.plane_normal.dot(loop_normal);
            out.plane_normal = if discr < 0.0 {
                (out.plane_normal - loop_normal) * 0.5
            } else {
                (out.plane_normal + loop_normal) * 0.5
            };
            area_sum += if area_sum.dot(loop_area) < 0.0 {
                -1.0 * loop_area
            } else {
                loop_area
            };
        }
    }

    // Not upstream (solidcore#3659): for several loops the plane normal is `area_sum`,
    // where upstream averages the loops' unit normals pairwise (`out.plane_normal`
    // above). For loops in one plane the sum points along the plane's normal and each
    // loop counts by the area of its chord polygon (the curves' sample points, as
    // upstream's Newell sum takes them); the average gives a sliver hole of almost no area,
    // whose normal a sub-tolerance gap can tip, as much weight as a loop before it. A
    // single loop's normal is chosen once per loop above, and loops whose summed vector
    // is not longer than its rounding (collinear curves, no area between them) or not
    // finite keep `out.plane_normal`.
    // The rounding: each component of `d1 x d2` is two products of rounded differences
    // and their difference, within `gamma(4) (|d1.y d2.z| + |d1.z d2.y|)`, at most
    // `gamma(4) |d1| |d2|`; summing the `n` pairs and the loops' vectors adds
    // `gamma(n + loops)` of the terms' sizes, so the sum's length is off by at most
    // `sqrt(3) gamma(n + loops + 4) area_scale`. The factor 2 covers the rounding of
    // the length and of `area_scale` themselves (each relative, far under 1). The
    // direction comes from `length_and_unit`, which scales before squaring, so a sum
    // whose squared length overflows keeps its direction; a coordinate that is not
    // finite gives `None` and upstream's average.
    if out.loop_counts.len() > 1 {
        let rounding = 3.0_f64.sqrt()
            * crate::nurbs::math::gamma(plane_base_count + out.loop_counts.len() + 4)
            * area_scale;
        if let Some((length, n)) = area_sum.length_and_unit() {
            if length > 2.0 * rounding {
                out.plane_normal = n;
            }
        }
    }

    // let the planeBase = Avg(All Plane Points)
    // operator/(v, d): plain division (`/=` guards tiny divisors)
    let count = plane_base_count as f64;
    out.plane_point = Vec3::new(
        out.plane_point.x / count,
        out.plane_point.y / count,
        out.plane_point.z / count,
    );

    // Now we can create the plane from normal, basepoint, extents
    out.plane_normal = out
        .plane_normal
        .unitize()
        .map_err(|_| failure(TopologyFailure::NoCurveGiven))?;

    // test every curve to see if it's on the plane
    for c in curves {
        let r = c.is_on_plane(k, out.plane_point, out.plane_normal, tol_3d * 1000.0, None)?;
        if !r.on_plane {
            out.on_plane = false;
            return Ok(out);
        }
    }
    Ok(out)
}

/// The points of the closed polygon [`find_outer_loops`] classifies a loop by: the
/// tessellations of the loop's curves, `span` of `curves` (indices into `all_curves`), each
/// run as `orients` says.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for an index out of range; those of the tessellations.
pub(crate) fn loop_polygon(
    k: &Kernel,
    all_curves: &[Curve],
    curves: &[usize],
    orients: &[OrientType],
    span: std::ops::Range<usize>,
) -> Result<Vec<Point3>> {
    // Tessellate parameters
    let ch = 0.0;
    let ang = 15.0;
    let min_segs = 2;
    let mut loop_tess_pts: Vec<Point3> = Vec::new();
    for jj in span {
        let crv = all_curves
            .get(at(curves, jj)?)
            .ok_or_else(|| null("curve index"))?;
        let tess = crv.tessellate(k, &crv.natural_interval(), ch, ang, min_segs)?;
        let mut pts = tess.points;
        if at(orients, jj)? == OrientType::Opposite {
            pts.reverse();
        }
        loop_tess_pts.extend(pts);
    }
    Ok(loop_tess_pts)
}

/// `FindOuterLoops`: classifies the loops of `curves` / `loop_counts` / `orients` (as
/// [`order_curves_into_loops`] gives them; `curves` are indices into `all_curves`) on the
/// plane with normal `plane_normal`: repeatedly the largest unclassified loop (by the
/// area of its tessellation) becomes an outer loop, oriented counter-clockwise, followed
/// by the unclassified loops inside it, oriented clockwise. Rewrites the three lists in
/// that order and returns the number of loops in each outer loop group.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for counts that do not match the lists or an index out of
/// range; those of the tessellations, areas and containment tests.
#[allow(clippy::too_many_lines)]
pub fn find_outer_loops(
    k: &Kernel,
    all_curves: &[Curve],
    curves: &mut Vec<usize>,
    loop_counts: &mut [usize],
    orients: &mut Vec<OrientType>,
    plane_normal: &mut Vec3,
    tol_3d: f64,
) -> Result<Vec<usize>> {
    // init outputs
    let mut outer_loop_counts = Vec::new();
    if loop_counts.is_empty() {
        return Ok(outer_loop_counts);
    }

    let num_curves = curves.len();
    let num_loops = loop_counts.len();

    let mut out_curves: Vec<usize> = Vec::new();
    let mut out_loops: Vec<usize> = Vec::new();
    let mut out_orients: Vec<OrientType> = Vec::new();
    let mut out_outer_loops: Vec<usize> = Vec::new();
    let mut in_loops: Vec<usize> = Vec::new();

    // set sInLoops[i] = Input loop[i] FirstCrv index
    let mut loop_index: usize = 0;
    for &c in loop_counts.iter() {
        in_loops.push(loop_index);
        loop_index = loop_index.wrapping_add(c);
    }

    let mut loop_areas = vec![0.0; num_loops];
    let mut loop_orients = vec![OrientType::Same; num_loops];
    let mut pt_seqs: Vec<PointSequence> = Vec::new();

    let mut next_loop_start: usize = 0;
    // for every loop - build sLoopAreas, sLoopOrients, sPtSeqs
    for ii in 0..num_loops {
        let this_loop_start = next_loop_start;
        next_loop_start = next_loop_start.wrapping_add(at(loop_counts, ii)?);
        let span = this_loop_start..next_loop_start;
        let loop_tess_pts = loop_polygon(k, all_curves, curves, orients, span)?;
        let mut seq = PointSequence::new(loop_tess_pts, tol_3d, true, Some(plane_normal));
        let area = seq.area()?;
        pt_seqs.push(seq);
        if let Some(o) = loop_orients.get_mut(ii) {
            *o = if area > 0.0 {
                OrientType::Same
            } else {
                OrientType::Opposite
            };
        }
        if let Some(a) = loop_areas.get_mut(ii) {
            *a = area.abs();
        }
    }

    let flip = |o: OrientType| {
        if o == OrientType::Same {
            OrientType::Opposite
        } else {
            OrientType::Same
        }
    };

    // while loops remain to be classified
    loop {
        let mut max_area = -1.0;
        let mut largest: usize = 0;

        // Find largest unprocessed loop - it's the next OuterLoop
        for (ii, &a) in loop_areas.iter().enumerate() {
            if a <= 0.0 {
                continue;
            }
            if a > max_area {
                max_area = a;
                largest = ii;
            }
        }

        // exit case - no unprocessed loops
        if max_area < 0.0 {
            break;
        }

        // get largest loop's start and end Curve indices
        let this_start = at(&in_loops, largest)?;
        let next_start = if largest + 1 >= num_loops {
            num_curves
        } else {
            at(&in_loops, largest + 1)?
        };

        // remember to flip CW outer loops (outerloops are stored CCW)
        let do_flip = at(&loop_orients, largest)? == OrientType::Opposite;
        for ii in this_start..next_start {
            let index = if do_flip {
                (next_start - 1) - (ii - this_start)
            } else {
                ii
            };
            let o = at(orients, index)?;
            out_curves.push(at(curves, index)?);
            out_orients.push(if do_flip { flip(o) } else { o });
        }
        out_loops.push(out_curves.len());

        // Mark Loop as processed (set its area to -1)
        if let Some(a) = loop_areas.get_mut(largest) {
            *a *= -1.0;
        }

        // for every inloop - classify Loop against current OuterLoop
        for ii in 0..num_loops {
            if ii == largest || at(&loop_areas, ii)? < 0.0 {
                continue;
            }

            let mut in_count: i32 = 0;
            let pts: Vec<Point3> = pt_seqs
                .get(ii)
                .ok_or_else(|| null("point sequence"))?
                .points()
                .to_vec();
            let num_pts = pts.len();
            for &p in &pts {
                let contain = pt_seqs
                    .get_mut(largest)
                    .ok_or_else(|| null("point sequence"))?
                    .point_containment(p)?;
                in_count += match contain {
                    PointContainment::Inside => 1,
                    PointContainment::Outside => -1,
                    _ => 0,
                };
                if in_count >= 2 || in_count <= -2 {
                    break;
                }
            }

            // classify the loop from the point classifications - allow for small sets
            let contained = in_count >= 2 || (in_count > 0 && num_pts < 3);
            if !contained {
                continue;
            }

            let this_start = at(&in_loops, ii)?;
            let next_start = if ii + 1 >= num_loops {
                num_curves
            } else {
                at(&in_loops, ii + 1)?
            };

            // Inner loops are output with 'Opposite' CW orientation
            let do_flip = at(&loop_orients, ii)? == OrientType::Same;
            for jj in this_start..next_start {
                let index = if do_flip {
                    (next_start - 1) - (jj - this_start)
                } else {
                    jj
                };
                let o = at(orients, index)?;
                out_curves.push(at(curves, index)?);
                out_orients.push(if do_flip { flip(o) } else { o });
            }
            out_loops.push(out_curves.len());

            // mark current loop as processed
            if let Some(a) = loop_areas.get_mut(ii) {
                *a *= -1.0;
            }
        }

        // set sOutOuterLoops[i] = NextOuterLoop StartIndex in sOutLoops array
        out_outer_loops.push(out_loops.len());
    }

    // set output
    *curves = out_curves;
    *orients = out_orients;

    // all loops list - from start indices back to curve counts per loop
    let first = at(&out_loops, 0)?;
    if let Some(c) = loop_counts.first_mut() {
        *c = first;
    }
    for ii in 1..num_loops {
        let v = at(&out_loops, ii)?.wrapping_sub(at(&out_loops, ii - 1)?);
        if let Some(c) = loop_counts.get_mut(ii) {
            *c = v;
        }
    }

    // OuterLoops list - back to Loop counts per OuterLoop
    if let Some(&f0) = out_outer_loops.first() {
        outer_loop_counts.push(f0);
    }
    for ii in 1..out_outer_loops.len() {
        outer_loop_counts.push(at(&out_outer_loops, ii)? - at(&out_outer_loops, ii - 1)?);
    }
    Ok(outer_loop_counts)
}

// ---- checks -------------------------------------------------------------------------------

/// `CheckFace`: `SM_ERR` (with a report) for a face without loops; otherwise
/// [`check_loop`] (unless `skip_check_loop`) and the loop orientation test (outer loop
/// first, the others inner, none of zero area) for every loop. Where some UV trim curve is
/// missing, the face's trims are made first and stay on `b` (not upstream, which checks
/// nothing then; #15040); where they cannot be made, the face fails the `UVTrimCurve` test
/// (report 1).
///
/// # Errors
///
/// `SM_ERR` as described; [`SolidError::InvalidInput`] for a face without surface (with
/// a loop to check); those of making the UV trim curves
/// ([`crate::topology::face::p3::create_uv_trim_curves`]), of
/// `SmFace::ComputeLoopOrientation` (`topology.face_p3`) and of [`check_loop`].
pub fn check_face(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    tol_3d: f64,
    mut alist: Option<&mut AssertArray>,
    skip_check_loop: bool,
) -> Result<()> {
    let face = EntityRef::Face(f);
    let loops = fp2::loops(b, f, false, None)?;

    // error - missing loops
    if loops.is_empty() {
        report(
            &mut alist,
            face,
            FACE_TYPE,
            "SmFace",
            LIST_CHECK_FACE,
            0,
            false,
            UNDEF_DOUBLE,
            UNDEF_DOUBLE,
        )?;
        return Err(failure(TopologyFailure::FaceWithoutLoops)); // Loops are missing
    }

    // (not upstream, which passes such a face unchecked: "it's not a problem when an edge
    // does not have a stored UVTrimCurve") A face whose edge uses have no UV trim curves is
    // checked like any other: its trims are made first, as the volume and mass properties
    // make them, so the check's answer does not depend on whether an earlier operation
    // filled them (definitions-and-certificates.md §7.2; #15040). A face whose trims cannot
    // be made fails the UVTrimCurve test: it is not passed unchecked.
    if !face_uv_curves_present(b, f)? {
        let made = face_create_uv_trim_curves(k, b, f);
        if let Err(e) = &made {
            if e.is_unported_or_cancelled() {
                return made;
            }
        }
        let present = made.is_ok() && face_uv_curves_present(b, f)?;
        report(
            &mut alist,
            face,
            FACE_TYPE,
            "SmFace",
            LIST_CHECK_FACE,
            1,
            present,
            UNDEF_DOUBLE,
            UNDEF_DOUBLE,
        )?;
        if !present {
            made?;
            return Err(failure(TopologyFailure::UvTrimCurvesNotMade));
        }
    }

    for (ii, &l) in loops.iter().enumerate() {
        if !skip_check_loop {
            let surface = b
                .face(f)?
                .surface
                .clone()
                .ok_or_else(|| null("face without surface"))?;
            check_loop(k, b, &surface, l, tol_3d, alist.as_deref_mut())?;
        }

        // Check the loop orientation results.
        let lo = face_compute_loop_orientation(k, b, f, l);
        let lo = match lo {
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            other => other,
        };
        report(
            &mut alist,
            face,
            FACE_TYPE,
            "SmFace",
            LIST_CHECK_FACE,
            2,
            lo.is_ok(),
            tol_3d,
            UNDEF_DOUBLE,
        )?;
        let lo = lo?;

        report(
            &mut alist,
            face,
            FACE_TYPE,
            "SmFace",
            LIST_CHECK_FACE,
            3,
            (ii == 0 && lo == OrientType::Same) || (ii != 0 && lo == OrientType::Opposite),
            UNDEF_DOUBLE,
            UNDEF_DOUBLE,
        )?;

        // signal bad loop errors: we want 1st Loop Outer, rest Inner
        if (ii == 0 && lo == OrientType::Opposite) || (ii != 0 && lo == OrientType::Same) {
            return Err(failure(TopologyFailure::LoopsMisoriented));
        }

        report(
            &mut alist,
            face,
            FACE_TYPE,
            "SmFace",
            LIST_CHECK_FACE,
            4,
            lo != OrientType::Unknown,
            UNDEF_DOUBLE,
            UNDEF_DOUBLE,
        )?;

        // Also check for zero-area loop.
        if lo == OrientType::Unknown {
            return Err(failure(TopologyFailure::LoopOrientationUndecided));
        }
    }
    Ok(())
}

/// `CheckFaces`: [`check_face`] (with loop checks) for every face.
///
/// # Errors
///
/// Those of [`check_face`].
pub fn check_faces(
    k: &Kernel,
    b: &mut Brep,
    faces: &[FaceId],
    tol_3d: f64,
    mut alist: Option<&mut AssertArray>,
) -> Result<()> {
    for &f in faces {
        check_face(k, b, f, tol_3d, alist.as_deref_mut(), false)?;
    }
    Ok(())
}

/// `sm_IsLoopUVGapWithinTolerance`: whether the UV gap from `start_uv` to `end_uv` on a
/// B-spline surface (any `SmBSplineSurface` kind) is certified closed: the gap's UV
/// rectangle lies in the natural domain and every control point of its covering patch
/// (or, for a zero-width rectangle, of the iso-parametric curve over the gap) has a
/// positive weight and lies within `xsect_tol_3d` of both endpoints, allowing for
/// the certified distance from a procedural blend's net to its definition.
/// Failures of the extraction give `false`.
///
/// # Errors
///
/// [`SolidError::Unported`] from the extraction.
pub fn is_loop_uv_gap_within_tolerance(
    k: &Kernel,
    surface: &Surface,
    start_uv: Point2,
    end_uv: Point2,
    start_point: Point3,
    end_point: Point3,
    xsect_tol_3d: f64,
) -> Result<bool> {
    // the extractions run on GetOrCreateGwNurbPointer: a plane makes its NURB (a failure
    // is their NER, which certifies nothing)
    let bss: Cow<'_, BSplineSurface> = match surface.kind_with_nurb(k)? {
        SurfaceKind::BSpline(b) => Cow::Borrowed(b),
        SurfaceKind::ProceduralBlend(pb) => {
            let b = pb.net();
            Cow::Borrowed(b)
        }
        SurfaceKind::BallPatch(bp) => {
            let b = bp.net();
            Cow::Borrowed(b)
        }
        SurfaceKind::Plane(p) => match p.base_with_nurb() {
            Ok(b) => b,
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => return Ok(false),
        },
        SurfaceKind::SurfOfRevolution(s) => Cow::Borrowed(s.base()),
        SurfaceKind::SurfOfExtrusion(s) => Cow::Borrowed(s.base()),
        SurfaceKind::Cone(s) => Cow::Borrowed(s.rev().base()),
        SurfaceKind::Sphere(s) => Cow::Borrowed(s.base().base()),
        SurfaceKind::Torus(s) => Cow::Borrowed(s.base().base()),
        // (dynamic_cast<const SmBSplineSurface*> fails: FALSE)
        SurfaceKind::CurveBounded(_)
        | SurfaceKind::Step(_)
        | SurfaceKind::SrfInVolume(_)
        | SurfaceKind::OffsetSurface(_) => return Ok(false),
    };

    let mut gap = Extent2d::new();
    gap.add_point(start_uv);
    gap.add_point(end_uv);

    // Only certify gaps inside the surface's natural domain.
    let nat = surface.natural_uv_domain_with_nurb(k)?;
    if gap.min().x < nat.min().x
        || gap.min().y < nat.min().y
        || gap.max().x > nat.max().x
        || gap.max().y > nat.max().y
    {
        return Ok(false);
    }

    let (points, weights) = if gap.x_length() == 0.0 || gap.y_length() == 0.0 {
        // A zero-width rectangle is an isoparametric curve, not a surface patch.
        let dir = if gap.x_length() == 0.0 {
            SurfParamType::U
        } else {
            SurfParamType::V
        };
        let param = if dir == SurfParamType::U {
            start_uv.x
        } else {
            start_uv.y
        };
        let gap_ivl = if dir == SurfParamType::U {
            gap.v_interval()
        } else {
            gap.u_interval()
        };
        if gap_ivl.length() <= 0.0 {
            return Ok(false);
        }
        let iso = match bss.create_iso_parametric_curve(
            k,
            dir,
            param,
            IsoCurveOptions {
                domain: None,
                uv_iso_curve: false,
            },
        ) {
            Ok(c) => c,
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => return Ok(false),
        };
        let mut curve = iso.curve;
        let mut trim = gap_ivl;
        match curve.trim(k, &mut trim, TrimMode::Notify) {
            Ok(()) => {}
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => return Ok(false),
        }
        // Trimming can snap to knots; the curve must still cover the whole gap.
        let civl = curve.natural_interval();
        if civl.min() > gap_ivl.min() || civl.max() < gap_ivl.max() {
            return Ok(false);
        }
        match curve.control_polygon() {
            Ok(x) => x,
            Err(_) => return Ok(false),
        }
    } else {
        // A gap one rounding error away from an isoline can be narrower than a
        // representable knot span. Extract a containing strip in that direction.
        // Only the hull and coverage tests below can certify the gap.
        let strip = |lo: f64, hi: f64, a: f64, z: f64| {
            let pad = f64::EPSILON.sqrt() * (z - a);
            if hi - lo < pad {
                ((lo - pad).max(a), (hi + pad).min(z))
            } else {
                (lo, hi)
            }
        };
        let (u0, u1) = strip(gap.min().x, gap.max().x, nat.min().x, nat.max().x);
        let (v0, v1) = strip(gap.min().y, gap.max().y, nat.min().y, nat.max().y);
        let enclosing = Extent2d::from_bounds(u0, v0, u1, v1);
        // Try the original rectangle first. Extraction may snap its limits to
        // knots; the extracted patch must still contain the full original gap.
        let extract = |domain: &Extent2d| -> Result<Option<BSplineSurface>> {
            let patch = match bss.copy_sub_patch(domain) {
                Ok(patch) => patch,
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Err(_) => return Ok(None),
            };
            let pd = patch.natural_uv_domain();
            let covers = pd.min().x <= gap.min().x
                && pd.min().y <= gap.min().y
                && pd.max().x >= gap.max().x
                && pd.max().y >= gap.max().y;
            Ok(covers.then_some(patch))
        };
        let patch = match extract(&gap)? {
            Some(patch) => patch,
            None if enclosing != gap => match extract(&enclosing)? {
                Some(patch) => patch,
                None => return Ok(false),
            },
            None => return Ok(false),
        };
        match patch.control_point_net() {
            Ok(net) => (net.points, net.weights),
            Err(_) => return Ok(false),
        }
    };
    if points.is_empty() {
        return Ok(false);
    }

    // The hull encloses the net B. At the same UV, |S - endpoint| is at most
    // |S - B| + |B - endpoint|. Round the remaining distance down if the
    // subtraction rounded up (when bound <= tolerance, FastTwoSum's residual).
    let bound = crate::surface::surface_cache::p3::definition_bound(surface);
    let remaining = xsect_tol_3d - bound;
    let net_tolerance = if xsect_tol_3d - remaining < bound {
        crate::geom::certified::next_down(remaining)
    } else {
        remaining
    };
    // Empty weights mean a nonrational curve or patch, with implicit unit weights.
    let rational = !weights.is_empty();
    for (i, p) in points.iter().enumerate() {
        let w = weights.get(i).copied().unwrap_or(0.0);
        #[allow(clippy::neg_cmp_op_on_partial_ord)] // upstream's NaN-safe tests
        if (rational && !(w > 0.0))
            || !(p.distance(start_point) <= net_tolerance)
            || !(p.distance(end_point) <= net_tolerance)
        {
            return Ok(false);
        }
    }
    Ok(true)
}

/// `SmTol::GetZoneTol3d(SmEdge*)`: the edge's tolerance, the system one for no edge.
fn edge_zone_tol(k: &Kernel, b: &Brep, e: Option<EdgeId>) -> Result<f64> {
    Ok(match e {
        Some(e) => tol::zone_tol3d(k, crate::topology::edge::tolerance(b, e)?),
        None => tol::zone_tol_3d(k, SmallTopoType::NormalSize),
    })
}

// A projected endpoint is known only modulo the natural period. Exact UV trims
// keep their chosen sheet. This lift is only for the UV gap test: surface points
// are evaluated at the original parameters so a real 3D gap cannot be hidden by
// a B-spline clamping an out-of-domain periodic representative.
fn nearest_period(value: f64, target: f64, period: f64) -> f64 {
    if !value.is_finite() || !target.is_finite() || !period.is_finite() || period <= 0.0 {
        return value;
    }
    let lifted = value + ((target - value) / period).round() * period;
    if lifted.is_finite() {
        lifted
    } else {
        value
    }
}

/// `CheckLoop`: for each pair of consecutive edge uses of the loop whose UV ends differ
/// (by more than `1e-10`), the surface points must be within the edges'
/// intersection tolerance (plus twice the shared vertex zone when each endpoint meets
/// its edge and vertex zones, WR-381, not upstream; else closure 3, signalled only) and
/// the UV jump must stay under a tenth of
/// the natural domain in each direction, unless both ends are singular in that
/// direction or the gap is certified by [`is_loop_uv_gap_within_tolerance`] (not across
/// a seam). A large UV jump gives closure 1 when an end is singular, else `SM_ERR`.
/// Projected ends without UV trims are compared on the nearest natural period in closed
/// directions (WR-440, not upstream); exact trim ends retain their sheet. The 3D gap is
/// always measured at the original parameters.
/// Returns the closure: 0 closed, 1 closed except at singularities, 3 not closed in 3D.
///
/// # Errors
///
/// `SM_ERR` for a large UV gap without singularity; [`SolidError::InvalidInput`] for a
/// loop without loop use; those of [`edge_uv_ends`], the evaluations and the
/// singularity tests.
pub fn check_loop(
    k: &Kernel,
    b: &mut Brep,
    surface: &Surface,
    l: LoopId,
    tol_3d: f64,
    mut alist: Option<&mut AssertArray>,
) -> Result<u32> {
    let lp = EntityRef::Loop(l);
    let mut closure = 0;
    let eus = loop_edgeuses(b, l)?;
    let n = eus.len();

    for ii in 0..n {
        let cur = at(&eus, ii)?;
        let current_uv = edge_uv_extremes(k, b, cur)?;
        let current_start = current_uv.start;
        let previous = if ii == 0 { n - 1 } else { ii - 1 };
        let prev = at(&eus, previous)?;
        let previous_uv = edge_uv_extremes(k, b, prev)?;
        let previous_end = previous_uv.end;

        // When UVPoints vary by more than 1e-10
        if previous_end.distance(current_start) > 1e-10 {
            let previous_end_3d = surface.evaluate_point(k, previous_end)?;
            let current_start_3d = surface.evaluate_point(k, current_start)?;
            let end_start_dist = previous_end_3d.distance(current_start_3d);

            let previous_zone = edge_zone_tol(k, b, eu1::edge(b, prev)?)?;
            let current_zone = edge_zone_tol(k, b, eu1::edge(b, cur)?)?;
            // Use the same bounded shared-vertex junction as IsClosed3d; the
            // surface-domain checks below still constrain the UV gap.
            let xsect = crate::topology::loopuse::junction_tolerance(
                k,
                b,
                prev,
                cur,
                [previous_end_3d, current_start_3d],
                [previous_zone, current_zone],
            )?;
            report(
                &mut alist,
                lp,
                LOOP_TYPE,
                "SmLoop",
                LIST_CHECK_LOOP,
                0,
                end_start_dist <= xsect,
                xsect,
                end_start_dist,
            )?;
            if end_start_dist > xsect {
                closure = 3; // SE_MSG: signalled, processing continues
            }

            let dom = surface.natural_uv_domain_with_nurb(k)?;
            let mut gap_start = current_start;
            let mut gap_end = previous_end;
            // WR-440 (#530), not upstream: upstream compares the raw representatives.
            if current_uv.start_weight.is_none() || previous_uv.end_weight.is_none() {
                for (start, end, period, direction) in [
                    (
                        &mut gap_start.x,
                        &mut gap_end.x,
                        dom.x_length(),
                        SurfParamType::U,
                    ),
                    (
                        &mut gap_start.y,
                        &mut gap_end.y,
                        dom.y_length(),
                        SurfParamType::V,
                    ),
                ] {
                    if period.is_finite()
                        && period > 0.0
                        && (*start - *end).abs() > period * 0.10
                        && surface.is_closed(k, &dom, direction, None, false)?.0
                    {
                        if current_uv.start_weight.is_none() {
                            *start = nearest_period(*start, *end, period);
                        } else {
                            *end = nearest_period(*end, *start, period);
                        }
                    }
                }
            }
            let sing1 = surface
                .is_singularity(k, previous_end, tol_3d, false)?
                .direction;
            let sing2 = surface
                .is_singularity(k, current_start, tol_3d, false)?
                .direction;
            let large_u = (gap_start.x - gap_end.x).abs() > dom.x_length() * 0.10;
            let large_v = (gap_start.y - gap_end.y).abs() > dom.y_length() * 0.10;
            let is_u = |d: SurfParamType| d == SurfParamType::U || d == SurfParamType::Both;
            let is_v = |d: SurfParamType| d == SurfParamType::V || d == SurfParamType::Both;
            let singular_u = is_u(sing1) && is_u(sing2);
            let singular_v = is_v(sing1) && is_v(sing2);
            let mut bounded = false;
            if end_start_dist <= xsect
                && ((large_u && !singular_u) || (large_v && !singular_v))
                && !(large_u
                    && !singular_u
                    && surface.is_closed(k, &dom, SurfParamType::U, None, false)?.0)
                && !(large_v
                    && !singular_v
                    && surface.is_closed(k, &dom, SurfParamType::V, None, false)?.0)
            {
                bounded = is_loop_uv_gap_within_tolerance(
                    k,
                    surface,
                    previous_end,
                    current_start,
                    previous_end_3d,
                    current_start_3d,
                    xsect,
                )?;
            }
            report(
                &mut alist,
                lp,
                LOOP_TYPE,
                "SmLoop",
                LIST_CHECK_LOOP,
                1,
                !large_u || singular_u || bounded,
                dom.x_length() * 0.10,
                (gap_start.x - gap_end.x).abs(),
            )?;
            report(
                &mut alist,
                lp,
                LOOP_TYPE,
                "SmLoop",
                LIST_CHECK_LOOP,
                2,
                !large_v || singular_v || bounded,
                dom.y_length() * 0.10,
                (gap_start.y - gap_end.y).abs(),
            )?;

            if (large_u || large_v) && !bounded {
                closure = 2;
                if sing1 != SurfParamType::Neither || sing2 != SurfParamType::Neither {
                    closure = 1;
                }
                if closure >= 2 {
                    return Err(failure(TopologyFailure::LoopJumpsInUv));
                }
            }
        }
    }
    Ok(closure)
}

// ---- surface and iso-curve tests ----------------------------------------------------------

/// `SurfaceContinuityCheck`: whether the surface is at least G1 in both directions
/// (neither minimum interior continuity is C0).
///
/// # Errors
///
/// `SM_ERR` for a discontinuous surface; those of `CalculateContinuities`.
pub fn surface_continuity_check(k: &Kernel, surface: &Surface) -> Result<bool> {
    let (cu, _) = surface.calculate_continuities(k, SurfParamType::U)?;
    let (cv, _) = surface.calculate_continuities(k, SurfParamType::V)?;
    if cu == ContinuityType::Discontinuous || cv == ContinuityType::Discontinuous {
        return Err(failure(TopologyFailure::SurfaceDiscontinuous));
    }
    Ok(!(cu == ContinuityType::C0 || cv == ContinuityType::C0))
}

/// `MirrorCurve`: reflects the UV curve's `side` coordinate (u for
/// [`SurfParamType::U`]) about the middle of `[low, high]` (`high - (x - low)`), keeping
/// the Euclidean control points `GetCanonical` returns, and makes the curve 2D.
/// `tolerance` is unused.
///
/// Upstream divides each control point by its weight a second time, so a rational curve
/// is moved and distorted instead of reflected (WR-98); the port does not.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a curve that is not an `SmBSplineCurve`; those of
/// `GetCanonical`, `SetCanonical` and `ConvertTo2D`.
pub fn mirror_curve(
    k: &Kernel,
    curve: &mut Curve,
    side: SurfParamType,
    low: f64,
    high: f64,
    tolerance: f64,
) -> Result<()> {
    let _ = tolerance; // NotUsed
    let coord = usize::from(side != SurfParamType::U);

    // Get the curve's control point info
    let canon = bspline_of(curve)?.canonical()?;
    let mut cps = canon.control_points;
    // Upstream then divides the Euclidean points `GetCanonical` returns by their
    // weights again (WR-98), which moves and distorts a rational curve; they are kept
    // as they are.
    for p in &mut cps {
        let v = p.component(coord);
        if let Ok(c) = p.component_mut(coord) {
            *c = high - (v - low);
        }
    }
    let data = CanonicalData {
        dim: canon.dim,
        degree: canon.degree,
        control_points: &cps,
        form: canon.form,
        knot_multiplicities: &canon.knot_multiplicities,
        knots: &canon.knots,
        knot_type: canon.knot_type,
        weights: if canon.weights.is_empty() {
            None
        } else {
            Some(&canon.weights)
        },
        trim: None,
    };
    match curve.kind_mut() {
        CurveKind::BSpline(bc) => bc.set_canonical(&data)?,
        CurveKind::Line(l) => {
            if l.base.gw_nurb().is_none() {
                let _ = l.make_nurb();
            }
            l.base.set_canonical(&data)?;
        }
        // SmBSplineCurve::SetCanonical on the base
        CurveKind::Ellipse(e) => e.base_mut().set_canonical(&data)?,
        CurveKind::Hyperbola(h) => h.base_mut().set_canonical(&data)?,
        CurveKind::Parabola(p) => p.base_mut().set_canonical(&data)?,
        _ => return Err(null("MirrorCurve: not a B-spline curve")),
    }
    curve.convert_to_2d(k)
}

/// `IsIsoCurve(cpUVCurve, eSide, dLow, d2DTolerance)`: whether every control point's
/// `side` coordinate is within `tol_2d` of `low`. Not upstream (WR-97): a curve whose
/// `GetCanonical` fails is an error, where upstream returns `SER(GetCanonical)`'s error
/// status as `TRUE` and so counts it as an iso curve.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a curve that is not an `SmBSplineCurve`; those of
/// [`BSplineCurve::canonical`] (such as `SM_ERR` without a NURB); [`SolidError::Unported`].
pub fn is_iso_curve_at(curve: &Curve, side: SurfParamType, low: f64, tol_2d: f64) -> Result<bool> {
    let canon = bspline_of(curve)?.canonical()?;
    let coord = usize::from(side != SurfParamType::U);
    for p in &canon.control_points {
        if (p.component(coord) - low).abs() > tol_2d {
            return Ok(false);
        }
    }
    Ok(true)
}

/// `IsIsoCurve(cpUVCurve, rSide, rdParameter)`: for u then v, when the curve's end
/// points agree in that coordinate within `SM_ZONE_TOL_3D / 10`, whether the curve is an
/// iso curve at their mean ([`is_iso_curve_at`]); the side and parameter of
/// the first that is.
///
/// # Errors
///
/// Those of the curve's ends and [`is_iso_curve_at`].
pub fn is_iso_curve(k: &Kernel, curve: &Curve) -> Result<Option<(SurfParamType, f64)>> {
    let tolerance = ZONE_TOL_3D / 10.0;
    let ends = curve.ends(k)?;
    for ii in 0..2 {
        let (s, e) = (ends.start.component(ii), ends.end.component(ii));
        if (s - e).abs() < tolerance {
            let side = if ii == 0 {
                SurfParamType::U
            } else {
                SurfParamType::V
            };
            let param = (s + e) / 2.0;
            if is_iso_curve_at(curve, side, param, tolerance)? {
                return Ok(Some((side, param)));
            }
        }
    }
    Ok(None)
}

/// `IsIsoCurveOnSeam`: whether the UV curve is an iso curve ([`is_iso_curve`]) on the
/// boundary (within a thousandth of the range) of a direction in which the surface is
/// closed.
///
/// # Errors
///
/// Those of [`is_iso_curve`] and the closure test.
pub fn is_iso_curve_on_seam(k: &Kernel, surface: &Surface, curve: &Curve) -> Result<bool> {
    Ok(iso_curve_seam(k, surface, curve)?.is_some())
}

/// Not upstream (#21421): the seam [`is_iso_curve_on_seam`] finds the UV curve on, as the
/// constant direction and the exact bound of the surface's natural domain in it (the range's
/// start when the curve's parameter is within a thousandth of the range of it, else its end);
/// `None` when the curve is not an iso curve on a seam.
///
/// # Errors
///
/// Those of [`is_iso_curve`] and the closure test.
pub fn iso_curve_seam(
    k: &Kernel,
    surface: &Surface,
    curve: &Curve,
) -> Result<Option<(SurfParamType, f64)>> {
    let Some((side, param)) = is_iso_curve(k, curve)? else {
        return Ok(None);
    };
    let bounds = surface.natural_uv_domain_with_nurb(k)?;
    let closed = surface.is_closed(k, &bounds, side, None, false)?.0;
    let (lo, hi) = if side == SurfParamType::U {
        (bounds.min().x, bounds.max().x)
    } else {
        (bounds.min().y, bounds.max().y)
    };
    let range = Extent1d::from_raw(lo, hi);
    let tolerance = range.length() / 1000.0;
    if !closed {
        return Ok(None);
    }
    Ok(if (param - range.min()).abs() < tolerance {
        Some((side, range.min()))
    } else if (param - range.max()).abs() < tolerance {
        Some((side, range.max()))
    } else {
        None
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nurbs::crv_basic::Curve as NlCurve;
    use crate::nurbs::math::{CPoint, NOW, NOZ};

    #[test]
    fn nearly_isoparametric_gap_uses_a_containing_strip() {
        use crate::nurbs::srf_basic::Surface as NlSurface;

        let k = Kernel::default();
        let height = 0.00044;
        let net = [0.0, 1.0].map(|u| [0.0, height].map(|v| CPoint::new(u, v, 0.0, NOW)).to_vec());
        let patch = NlSurface::new(
            net.to_vec(),
            1,
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![0.0, 0.0, height, height],
        )
        .unwrap();
        let surface = Surface::from(BSplineSurface::from_nurb(patch, false));
        let u = 0.125_f64;
        let start = Point2::new(u, 0.0);
        let end = Point2::new(f64::from_bits(u.to_bits() + 1), height);
        let a = surface.evaluate_point(&k, start).unwrap();
        let z = surface.evaluate_point(&k, end).unwrap();
        assert!(is_loop_uv_gap_within_tolerance(&k, &surface, start, end, a, z, 0.0005).unwrap());
        assert!(!is_loop_uv_gap_within_tolerance(&k, &surface, start, end, a, z, 0.0004).unwrap());
    }

    #[test]
    fn a_blend_gap_reserves_the_certified_distance_from_its_net() {
        let (k, blend) = crate::surface::extend::tests::round_blend(1, true);
        let bound = blend.bound();
        let net = Surface::from(blend.net().clone());
        let surface = Surface::from(blend);
        // Finite length along the straight generator and a one-ulp gap across it.
        let start = Point2::new(0.25, 0.5);
        let end = Point2::new(0.5, crate::geom::certified::next_up(start.y));
        let a = surface.evaluate_point(&k, start).unwrap();
        let z = surface.evaluate_point(&k, end).unwrap();
        let distance = a.distance(z);
        let fits = |s: &Surface, tol| {
            is_loop_uv_gap_within_tolerance(&k, s, start, end, a, z, tol).unwrap()
        };
        assert!(fits(&net, distance + bound / 2.0));
        assert!(!fits(&surface, distance + bound / 2.0));
        assert!(fits(&surface, distance + 2.0 * bound));
    }

    #[test]
    fn original_g1_trim_retains_surface_identity_and_issued_face_owner() {
        use crate::curve::line::Line;
        use crate::geom::attribute::AttributeStore;
        use crate::surface::plane::Plane;
        use crate::topology::brep::{p1, p3};
        use crate::topology::edge::NotifyEnv;

        let mut k = Kernel::default();
        let mut b = p3::new_brep(&mut k, tol::USE_DEFAULT, tol::USE_DEFAULT).unwrap();
        let serial = p3::notify_serial(&mut k.context, &mut b).unwrap();
        let key_of = |entity| p3::topology_ref(serial, entity);
        let mut records = crate::topology::topology::NotifyRecords::new();
        p3::seed_records(&mut records, &b, &key_of);
        let mut attributes = AttributeStore::default();
        let mut surface = Surface::new(SurfaceKind::Plane(Plane::from_normal(
            Vec3::ZERO,
            Vec3::new(0.0, 0.0, 1.0),
        )));
        let original_key = k
            .context
            .geometry_key(surface.notify_identity_slot())
            .unwrap();
        let uv = [
            Point2::new(0.0, 0.0),
            Point2::new(1.0, 0.0),
            Point2::new(1.0, 1.0),
            Point2::new(0.0, 1.0),
        ];
        let points = uv.map(|p| surface.evaluate_point(&k, p).unwrap());
        let interval = Extent1d::from_min_max(0.0, 1.0);
        let curves = (0..4)
            .map(|i| {
                Curve::from(
                    Line::create_line_segment(3, points[i], points[(i + 1) % 4], Some(&interval))
                        .unwrap(),
                )
            })
            .collect();
        let input = TrimInput {
            loop_counts: vec![4],
            curves,
            orientations: vec![OrientType::Same; 4],
            loop_points: Vec::new(),
            surface,
            uv_domain: Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0),
            surface_orientation: OrientType::Same,
        };
        let region = b.infinite_region();
        // This is the original public trim entry, not a constructor control. No
        // callbacks are requested; keys still come from the actual kernel context.
        let mut env = NotifyEnv {
            records: &mut records,
            attributes: &mut attributes,
            context: None,
            key_of: &key_of,
        };
        let made = trim_surface_with_model_space_curves(
            &mut k, &mut b, region, 1.0e-5, input, true, false, false, &mut env,
        )
        .unwrap();
        assert_eq!(made.len(), 1);
        assert_eq!(p1::vertices(&b, None).unwrap().len(), 4);
        assert_eq!(p1::edges(&b, None).unwrap().len(), 4);
        assert_eq!(p1::faces(&b, None).unwrap(), made);
        assert_eq!(b.tolerance(), 1.0e-5);
        let face = made[0];
        let installed = b.face(face).unwrap().surface.as_ref().unwrap();
        assert_eq!(
            (installed.notify_key(), installed.owner()),
            (Some(original_key), Some(key_of(EntityRef::Face(face)))),
            "the original surface must remain the face's surface under the caller's issued owner"
        );
    }

    #[test]
    fn retained_original_trim_records_consumption_and_installation() {
        use crate::curve::line::Line;
        use crate::geom::attribute::AttributeStore;
        use crate::surface::plane::Plane;
        use crate::topology::brep::{p1, p3};
        use crate::topology::edge::NotifyEnv;

        // 0 success; 1 native early null region; 2 native early non-G1;
        // 3 face-builder validation failure after its ownership handoff;
        // 4 a real degenerate curve makes an edgeless face, then repair fails.
        for mode in 0..5 {
            let mut k = Kernel::default();
            let mut b = p3::new_brep(&mut k, tol::USE_DEFAULT, tol::USE_DEFAULT).unwrap();
            let serial = p3::notify_serial(&mut k.context, &mut b).unwrap();
            let key_of = |entity| p3::topology_ref(serial, entity);
            let mut records = crate::topology::topology::NotifyRecords::new();
            p3::seed_records(&mut records, &b, &key_of);
            let mut attributes = AttributeStore::default();
            let mut surface = if mode == 2 {
                let net = (0..3)
                    .map(|i| {
                        (0..2)
                            .map(|j| {
                                CPoint::new(
                                    0.5 * f64::from(i),
                                    f64::from(j),
                                    if i == 1 { 0.25 } else { 0.0 },
                                    1.0,
                                )
                            })
                            .collect()
                    })
                    .collect();
                let nurb = crate::nurbs::srf_basic::Surface::new(
                    net,
                    1,
                    1,
                    vec![0.0, 0.0, 0.5, 1.0, 1.0],
                    vec![0.0, 0.0, 1.0, 1.0],
                )
                .unwrap();
                Surface::from(BSplineSurface::from_nurb(nurb, false))
            } else {
                Surface::from(Plane::from_normal(Vec3::ZERO, Vec3::new(0.0, 0.0, 1.0)))
            };
            let original_key = k
                .context
                .geometry_key(surface.notify_identity_slot())
                .unwrap();
            let uv = [
                Point2::new(0.0, 0.0),
                Point2::new(1.0, 0.0),
                Point2::new(1.0, 1.0),
                Point2::new(0.0, 1.0),
            ];
            let points = uv.map(|p| surface.evaluate_point(&k, p).unwrap());
            let interval = Extent1d::from_min_max(0.0, 1.0);
            let curves = (0..4)
                .map(|i| {
                    Curve::from(
                        Line::create_line_segment(
                            3,
                            points[i],
                            points[(i + 1) % 4],
                            Some(&interval),
                        )
                        .unwrap(),
                    )
                })
                .collect();
            let curves = if mode == 4 {
                let point = CPoint::new(0.0, 0.0, 0.0, NOW);
                let curve = NlCurve::new(vec![point, point], 1, vec![0.0, 0.0, 1.0, 1.0]).unwrap();
                vec![Curve::from(BSplineCurve::from_nurb(curve, 3, false))]
            } else {
                curves
            };
            let input = TrimCurvesInput {
                loop_counts: if mode == 3 {
                    Vec::new()
                } else if mode == 4 {
                    vec![1]
                } else {
                    vec![4]
                },
                curves,
                orientations: vec![OrientType::Same; 4],
                loop_points: Vec::new(),
                uv_domain: Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0),
                surface_orientation: OrientType::Same,
            };
            let mut transfer = TrimSurfaceTransfer::new(surface);
            let region = if mode == 1 { None } else { b.infinite_region() };
            let mut env = NotifyEnv {
                records: &mut records,
                attributes: &mut attributes,
                context: None,
                key_of: &key_of,
            };
            let result = trim_surface_with_model_space_curves_transfer(
                &mut k,
                &mut b,
                region,
                1e-5,
                input,
                &mut transfer,
                &mut env,
            );
            match transfer.into_location().unwrap() {
                TrimSurfaceLocation::Installed(face) => {
                    if mode == 4 {
                        assert!(result
                            .as_ref()
                            .is_err_and(|e| e.upstream_status() == Some(crate::error::SM_ERR)));
                        assert_eq!(p1::faces(&b, None).unwrap(), vec![face]);
                        assert!(b.face(face).unwrap().loops.is_empty());
                    } else {
                        assert_eq!(mode, 0);
                        assert_eq!(result.unwrap(), vec![face]);
                        assert_eq!(p1::vertices(&b, None).unwrap().len(), 4);
                        assert_eq!(p1::edges(&b, None).unwrap().len(), 4);
                    }
                    let installed = b.face(face).unwrap().surface.as_ref().unwrap();
                    assert_eq!(installed.notify_key(), Some(original_key));
                    assert_eq!(installed.owner(), Some(key_of(EntityRef::Face(face))));
                    assert_eq!(
                        b.geometry_owner_keys.get(&EntityRef::Face(face)),
                        Some(&key_of(EntityRef::Face(face)))
                    );
                }
                TrimSurfaceLocation::Destroyed => {
                    assert!(mode == 1 || mode == 2);
                    let code = if mode == 1 {
                        SM_ERR_NULL_POINTER
                    } else {
                        crate::error::SM_ERR
                    };
                    assert!(result
                        .as_ref()
                        .is_err_and(|e| e.upstream_status() == Some(code)));
                    assert!(p1::faces(&b, None).unwrap().is_empty());
                }
                TrimSurfaceLocation::Owned(surface) => {
                    assert_eq!(mode, 3);
                    assert!(result.is_err());
                    assert_eq!(surface.notify_key(), Some(original_key));
                    assert_eq!(surface.owner(), None);
                }
            }
        }
    }

    fn uv_line(a: [f64; 2], b: [f64; 2]) -> Curve {
        let pw = vec![
            CPoint::new(a[0], a[1], NOZ, NOW),
            CPoint::new(b[0], b[1], NOZ, NOW),
        ];
        let nl = NlCurve::new(pw, 1, vec![0.0, 0.0, 1.0, 1.0]).unwrap();
        Curve::from(BSplineCurve::from_nurb(nl, 2, false))
    }

    fn line3(a: [f64; 3], b: [f64; 3]) -> Curve {
        let pw = vec![
            CPoint::new(a[0], a[1], a[2], NOW),
            CPoint::new(b[0], b[1], b[2], NOW),
        ];
        let nl = NlCurve::new(pw, 1, vec![0.0, 0.0, 1.0, 1.0]).unwrap();
        Curve::from(BSplineCurve::from_nurb(nl, 3, false))
    }

    /// The exact homogeneous control points of the native fixture
    /// `mirror_rational_divides_twice`: a 2D rational quadratic whose middle control
    /// point is `(0.5, 0.5, NOZ, w)`, i.e. the Euclidean point `(0.5/w, 0.5/w)`.
    fn mirror_rational_fixture_curve() -> Curve {
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let pw = vec![
            CPoint::new(0.0, 0.0, NOZ, 1.0),
            CPoint::new(0.5, 0.5, NOZ, w),
            CPoint::new(1.0, 0.0, NOZ, 1.0),
        ];
        let nl = NlCurve::new(pw, 2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0]).unwrap();
        Curve::from(BSplineCurve::from_nurb(nl, 2, false))
    }

    /// A rational quadratic built from known Euclidean control points and weights
    /// (`CPoint` is homogeneous, so each point is stored as `(w*x, w*y, NOZ, w)`).
    fn mirror_rational_euclidean_curve() -> (Curve, [[f64; 2]; 3], [f64; 3]) {
        let points = [[0.0, 0.0], [0.5, 0.5], [1.0, 0.0]];
        let weights = [1.0, std::f64::consts::FRAC_1_SQRT_2, 1.0];
        let pw = points
            .iter()
            .zip(weights)
            .map(|(p, w)| CPoint::new(w * p[0], w * p[1], NOZ, w))
            .collect();
        let nl = NlCurve::new(pw, 2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0]).unwrap();
        (
            Curve::from(BSplineCurve::from_nurb(nl, 2, false)),
            points,
            weights,
        )
    }

    /// The rational quadratic Bernstein value of known Euclidean control points.
    fn rational_quadratic(points: &[[f64; 2]; 3], weights: &[f64; 3], t: f64) -> [f64; 2] {
        let mt = 1.0 - t;
        let b = [mt * mt, 2.0 * mt * t, t * t];
        let den = b[0] * weights[0] + b[1] * weights[1] + b[2] * weights[2];
        let mut out = [0.0; 2];
        for (i, slot) in out.iter_mut().enumerate() {
            *slot = (b[0] * weights[0] * points[0][i]
                + b[1] * weights[1] * points[1][i]
                + b[2] * weights[2] * points[2][i])
                / den;
        }
        out
    }

    fn assert_close(got: f64, want: f64, what: &str) {
        if want == 0.0 {
            assert_eq!(got, 0.0, "{what}: got {got:?}, want exactly 0");
            return;
        }
        let tol = 1e-10 * got.abs().max(want.abs());
        assert!(
            (got - want).abs() <= tol,
            "{what}: got {got:?}, want {want:?}"
        );
    }

    /// `mirror_curve` with the WR-98 fix must reflect the rational curve: canonical
    /// Euclidean control points reflect in `side` and keep every other component, the
    /// weights, knots and degree; evaluation follows the same reflection.
    fn assert_mirror_rational(
        k: &Kernel,
        curve: &mut Curve,
        side: SurfParamType,
        low: f64,
        high: f64,
    ) {
        let coord = usize::from(side != SurfParamType::U);
        let before = bspline_of(curve).unwrap().canonical().unwrap();
        assert_eq!(before.control_points.len(), 3);
        assert_eq!(before.weights.len(), 3);
        let ts = [0.0, 0.25, 0.5, 0.75, 1.0];
        let original: Vec<Point3> = ts
            .iter()
            .map(|&t| curve.evaluate_point(k, t).unwrap())
            .collect();

        mirror_curve(k, curve, side, low, high, 0.0).unwrap();

        let after = bspline_of(curve).unwrap().canonical().unwrap();
        assert_eq!(after.dim, 2);
        assert_eq!(after.degree, before.degree);
        assert_eq!(after.knots, before.knots);
        assert_eq!(after.knot_multiplicities, before.knot_multiplicities);
        assert_eq!(after.weights, before.weights, "weights must be preserved");
        for (index, (old, new)) in before
            .control_points
            .iter()
            .zip(&after.control_points)
            .enumerate()
        {
            for i in 0..3 {
                let want = if i == coord {
                    high - (old.component(i) - low)
                } else {
                    old.component(i)
                };
                assert_close(
                    new.component(i),
                    want,
                    &format!("control point {index} component {i}"),
                );
            }
        }

        for (&t, old) in ts.iter().zip(&original) {
            let mut want = *old;
            let c = want.component(coord);
            *want.component_mut(coord).unwrap() = high - (c - low);
            let got = curve.evaluate_point(k, t).unwrap();
            for i in 0..3 {
                assert_close(
                    got.component(i),
                    want.component(i),
                    &format!("t={t} component {i}"),
                );
            }
        }
    }

    /// The same invariant on a curve whose Euclidean control points and weights are
    /// known independently, checked against a rational Bernstein oracle.
    fn assert_mirror_rational_analytic(k: &Kernel, side: SurfParamType, low: f64, high: f64) {
        let coord = usize::from(side != SurfParamType::U);
        let (mut curve, points, weights) = mirror_rational_euclidean_curve();
        let ts = [0.0, 0.25, 0.5, 0.75, 1.0];
        for &t in &ts {
            let want = rational_quadratic(&points, &weights, t);
            let got = curve.evaluate_point(k, t).unwrap();
            assert_close(got.x, want[0], &format!("before t={t} x"));
            assert_close(got.y, want[1], &format!("before t={t} y"));
        }

        mirror_curve(k, &mut curve, side, low, high, 0.0).unwrap();

        for &t in &ts {
            let mut want = rational_quadratic(&points, &weights, t);
            want[coord] = high - (want[coord] - low);
            let got = curve.evaluate_point(k, t).unwrap();
            assert_close(got.x, want[0], &format!("after t={t} x"));
            assert_close(got.y, want[1], &format!("after t={t} y"));
        }
    }

    // A closed topological edge with a small geometric trim gap at its vertex.
    fn vertex_gap_loop(gap: f64, vertex_tol: f64, same_vertex: bool) -> (Brep, LoopId) {
        use crate::topology::{
            Edge, Edgeuse, EdgeuseOwner, Loop, Loopuse, LoopuseStart, Vertex, Vertexuse,
            VertexuseId,
        };
        let mut b = Brep::new();
        let v = b
            .add_vertex_record(Vertex {
                point: Vec3::ZERO,
                tolerance: vertex_tol,
                ..Vertex::default()
            })
            .unwrap();
        let other = if same_vertex {
            v
        } else {
            b.add_vertex_record(Vertex {
                point: Vec3::new(gap, 0.0, 0.0),
                tolerance: vertex_tol,
                ..Vertex::default()
            })
            .unwrap()
        };
        let e = b
            .add_edge_record(Edge {
                vertices: [v, other],
                curve: None,
                interval: Extent1d::from_min_max(0.0, 1.0),
                tolerance: 5.8e-6,
                edgeuses: vec![EdgeuseId::from_index(0), EdgeuseId::from_index(1)],
            })
            .unwrap();
        let l = b
            .add_loop_record(Loop {
                face: FaceId::from_index(0),
                edges: Vec::new(),
                loopuse: Some(crate::topology::LoopuseId::from_index(0)),
            })
            .unwrap();
        let lu = b
            .add_loopuse_record(Loopuse {
                loop_: Some(l),
                start: LoopuseStart::Edgeuse(Some(EdgeuseId::from_index(0))),
                ..Loopuse::default()
            })
            .unwrap();
        for (i, vertex) in [v, other].into_iter().enumerate() {
            let eu = EdgeuseId::from_index(i as u32);
            b.add_vertexuse_record(Vertexuse {
                vertex: Some(vertex),
                ..Vertexuse::default()
            })
            .unwrap();
            b.add_edgeuse_record(Edgeuse {
                edge: Some(e),
                owner: EdgeuseOwner::Loopuse(Some(lu)),
                ccw: Some(eu),
                cw: Some(eu),
                vertexuse: Some(VertexuseId::from_index(i as u32)),
                orientation: if i == 0 {
                    OrientType::Same
                } else {
                    OrientType::Opposite
                },
                uv_trim_curve: (i == 0).then(|| uv_line([0.0, 0.0], [gap, 0.0])),
                ..Edgeuse::default()
            })
            .unwrap();
        }
        (b, l)
    }

    #[test]
    fn issue_476_loop_gap_uses_shared_vertex_tolerance() {
        let k = Kernel::default();
        let surface = Surface::from(crate::surface::plane::Plane::from_normal(
            Vec3::ZERO,
            Vec3::Z,
        ));
        for (gap, vertex_tol, same_vertex, expected) in [
            (1.3e-5, 2.6e-5, true, 0),
            (2.6e-5, 2.6e-5, true, 0),
            (2.61e-5, 2.6e-5, true, 0),
            (3.19e-5, 2.6e-5, true, 3), // One endpoint exceeds vertex + edge zone.
            (1.3e-5, 1e-6, true, 3),
            (1e-5, 1e-6, true, 0), // Existing edge intersection tolerance remains valid.
            (1.3e-5, 2.6e-5, false, 3), // Unrelated vertices cannot bridge the gap.
        ] {
            for start in 0..2 {
                let (mut b, l) = vertex_gap_loop(gap, vertex_tol, same_vertex);
                b.loopuse_mut(crate::topology::LoopuseId::from_index(0))
                    .unwrap()
                    .start =
                    crate::topology::LoopuseStart::Edgeuse(Some(EdgeuseId::from_index(start)));
                assert_eq!(
                    check_loop(&k, &mut b, &surface, l, 1e-5, None).unwrap(),
                    expected,
                    "gap={gap}, vertex_tol={vertex_tol}, shared={same_vertex}, start={start}"
                );
            }
        }
    }

    #[test]
    fn issue_476_loop_junction_uses_previous_end_not_previous_start() {
        use crate::topology::{Edge, Edgeuse, VertexId, Vertexuse, VertexuseId};
        let k = Kernel::default();
        let (mut b, l) = vertex_gap_loop(1.3e-5, 2.6e-5, false);
        // The first edge leaves a tight vertex; its far end joins the second edge
        // at the widened vertex. Looking at the previous start gives the wrong limit.
        b.vertex_mut(VertexId::from_index(0)).unwrap().tolerance = 1e-6;
        b.edgeuse_mut(EdgeuseId::from_index(0))
            .unwrap()
            .uv_trim_curve = Some(uv_line([0.0, 0.0], [0.5, 0.0]));
        let e = b
            .add_edge_record(Edge {
                vertices: [VertexId::from_index(1), VertexId::from_index(0)],
                interval: Extent1d::from_min_max(0.0, 1.0),
                tolerance: 5.8e-6,
                curve: None,
                edgeuses: vec![EdgeuseId::from_index(2), EdgeuseId::from_index(3)],
            })
            .unwrap();
        for (i, vertex) in [(2, 1), (3, 0)] {
            let vu = b
                .add_vertexuse_record(Vertexuse {
                    vertex: Some(VertexId::from_index(vertex)),
                    ..Vertexuse::default()
                })
                .unwrap();
            let mut eu: Edgeuse = b.edgeuse(EdgeuseId::from_index(i - 2)).unwrap().clone();
            eu.edge = Some(e);
            eu.vertexuse = Some(vu);
            eu.uv_trim_curve = (i == 2).then(|| uv_line([0.5 + 1.3e-5, 0.0], [0.0, 0.0]));
            b.add_edgeuse_record(eu).unwrap();
        }
        for (a, c) in [(0, 2), (2, 0), (1, 3), (3, 1)] {
            let eu = b.edgeuse_mut(EdgeuseId::from_index(a)).unwrap();
            eu.ccw = Some(EdgeuseId::from_index(c));
            eu.cw = eu.ccw;
        }
        let surface = Surface::from(crate::surface::plane::Plane::from_normal(
            Vec3::ZERO,
            Vec3::Z,
        ));
        // FromNormal chooses its own UV axes: UV (0.5, 0) need not map to
        // world (0.5, 0, 0). Put the shared vertex at the actual trim endpoint.
        b.vertex_mut(VertexId::from_index(1)).unwrap().point =
            surface.evaluate_point(&k, Point2::new(0.5, 0.0)).unwrap();
        for start in 0..4 {
            b.loopuse_mut(crate::topology::LoopuseId::from_index(0))
                .unwrap()
                .start = crate::topology::LoopuseStart::Edgeuse(Some(EdgeuseId::from_index(start)));
            assert_eq!(
                check_loop(&k, &mut b, &surface, l, 1e-5, None).unwrap(),
                0,
                "loop start edge use {start}"
            );
        }
        // Missing endpoint topology must fall back to the edges, not another vertex.
        b.vertexuse_mut(VertexuseId::from_index(2)).unwrap().vertex = None;
        assert_eq!(check_loop(&k, &mut b, &surface, l, 1e-5, None).unwrap(), 3);
    }

    #[test]
    fn issue_530_projected_rotational_sweep_loops_cross_periodic_seams() {
        for (start, end) in [
            ([2.0, 0.0, 0.0], [2.0, 0.0, 3.0]),
            ([2.0, 0.0, 0.0], [1.0, 0.0, 3.0]),
            ([1.0, 0.0, 0.0], [2.0, 0.0, 3.0]),
        ] {
            let mut k = Kernel::default();
            let mut b =
                crate::topology::brep::p3::new_brep(&mut k, tol::USE_DEFAULT, tol::USE_DEFAULT)
                    .unwrap();
            crate::primitive::primitive_creation::p1::analytic_rotational_sweep(
                &mut k,
                &mut b,
                &line3(start, end),
                Vec3::ZERO,
                Vec3::Z,
            )
            .unwrap();
            let loops: Vec<_> = b.loops().iter().map(|(id, _)| id).collect();
            assert!(!loops.is_empty());
            let mut mixed_seams = 0;
            for l in loops {
                let eus = loop_edgeuses(&b, l).unwrap();
                assert!(!eus.is_empty());
                let surface = b
                    .face(b.loop_(l).unwrap().face)
                    .unwrap()
                    .surface
                    .clone()
                    .unwrap();
                // The sweep keeps the natural sides of its face as the loop's UV trims
                // (WR-722), and the loop closes on them as built.
                assert!(eus
                    .iter()
                    .all(|&eu| eu1::uv_trim_curve(&b, eu).unwrap().0.is_some()));
                assert_eq!(
                    check_loop(&k, &mut b, &surface, l, 1e-5, None).unwrap(),
                    0,
                    "kept trims, profile {start:?} -> {end:?}"
                );
                // The rest is about ends found by projection: the loop without its trims.
                for &eu in &eus {
                    eu1::delete_uv_trim_curve(&mut b, eu).unwrap();
                }
                assert_eq!(
                    check_loop(&k, &mut b, &surface, l, 1e-5, None).unwrap(),
                    0,
                    "profile {start:?} -> {end:?}"
                );
                // One seam retains its exact curve on the far side, while its
                // neighbours' vertex projections choose the near side.
                for eu in eus {
                    let (mut a, mut z) = edge_uv_ends(&k, &mut b, eu).unwrap();
                    if a.y == z.y {
                        continue;
                    }
                    a.x = surface.natural_uv_domain_if_built().max().x;
                    z.x = a.x;
                    if eu1::orientation(&b, eu).unwrap() == OrientType::Opposite {
                        core::mem::swap(&mut a, &mut z);
                    }
                    b.edgeuse_mut(eu).unwrap().uv_trim_curve =
                        Some(uv_line([a.x, a.y], [z.x, z.y]));
                    assert_eq!(
                        check_loop(&k, &mut b, &surface, l, 1e-5, None).unwrap(),
                        0,
                        "mixed seam {eu:?}, profile {start:?} -> {end:?}"
                    );
                    mixed_seams += 1;
                    // A short physical gap must still fail after lifting the U
                    // representative (including at a clamped surface boundary).
                    a.y += 0.001;
                    z.y += 0.001;
                    b.edgeuse_mut(eu).unwrap().uv_trim_curve =
                        Some(uv_line([a.x, a.y], [z.x, z.y]));
                    let mut reports = AssertArray::new();
                    assert_eq!(
                        check_loop(&k, &mut b, &surface, l, 1e-5, Some(&mut reports)).unwrap(),
                        3
                    );
                    assert!(!reports.is_empty());
                    b.edgeuse_mut(eu).unwrap().uv_trim_curve = None;
                }
                // An exact UV polygon with one deliberately misplaced seam must
                // retain its failure, even though both seam sides map to the same
                // points in 3D. No endpoint here comes from projection.
                let eus = loop_edgeuses(&b, l).unwrap();
                let d = surface.natural_uv_domain_if_built();
                let (u0, u1, v0, v1) = (d.min().x, d.max().x, d.min().y, d.max().y);
                let corners = [
                    ([u0, v1], [u0, v0]),
                    ([u0, v0], [u1, v0]),
                    ([u1, v0], [u1, v1]),
                    ([u1, v1], [u0, v1]),
                ];
                assert_eq!(eus.len(), corners.len());
                for (&eu, (mut a, mut z)) in eus.iter().zip(corners) {
                    if eu1::orientation(&b, eu).unwrap() == OrientType::Opposite {
                        core::mem::swap(&mut a, &mut z);
                    }
                    b.edgeuse_mut(eu).unwrap().uv_trim_curve = Some(uv_line(a, z));
                }
                assert_eq!(check_loop(&k, &mut b, &surface, l, 1e-5, None).unwrap(), 0);
                let eu = eus[0];
                b.edgeuse_mut(eu).unwrap().uv_trim_curve = Some(uv_line([u1, v1], [u1, v0]));
                assert!(check_loop(&k, &mut b, &surface, l, 1e-5, None).is_err());
            }
            assert!(
                mixed_seams > 0,
                "profile {start:?} -> {end:?}: no mixed seam"
            );
        }
    }

    // Both CheckLoop fixes on one junction: a seam edge use keeps its exact UV trim on
    // the far sheet (WR-440 lifts its projected neighbours) and is displaced in V by a
    // 3D gap that only the widened shared vertices cover (WR-381). Together they close
    // the loop; with the vertices at their own tolerances the same 3D gap is still
    // closure 3.
    #[test]
    fn issue_476_and_530_fixes_combine_on_a_mixed_seam_gap() {
        use crate::topology::VertexId;
        let mut k = Kernel::default();
        let mut b = crate::topology::brep::p3::new_brep(&mut k, tol::USE_DEFAULT, tol::USE_DEFAULT)
            .unwrap();
        crate::primitive::primitive_creation::p1::analytic_rotational_sweep(
            &mut k,
            &mut b,
            &line3([2.0, 0.0, 0.0], [2.0, 0.0, 3.0]),
            Vec3::ZERO,
            Vec3::Z,
        )
        .unwrap();
        // The sweep keeps the natural sides of its face as UV trims (WR-722). Here one seam
        // keeps an exact trim beside neighbours whose ends are projected, so the kept
        // trims go first.
        for eu in b.edgeuses().iter().map(|(id, _)| id).collect::<Vec<_>>() {
            eu1::delete_uv_trim_curve(&mut b, eu).unwrap();
        }
        let own_tolerances: Vec<f64> = (0..b.vertices().len())
            .map(|i| b.vertex(VertexId::from_index(i as u32)).unwrap().tolerance)
            .collect();
        assert!(own_tolerances.iter().all(|&t| t < 1e-4));
        let set_vertex_tolerances = |b: &mut Brep, widened: bool| {
            for (i, &own) in own_tolerances.iter().enumerate() {
                b.vertex_mut(VertexId::from_index(i as u32))
                    .unwrap()
                    .tolerance = if widened { 0.01 } else { own };
            }
        };
        set_vertex_tolerances(&mut b, true);
        let loops: Vec<_> = b.loops().iter().map(|(id, _)| id).collect();
        let mut checked = 0;
        for l in loops {
            let surface = b
                .face(b.loop_(l).unwrap().face)
                .unwrap()
                .surface
                .clone()
                .unwrap();
            let Some(eu) = loop_edgeuses(&b, l).unwrap().into_iter().find(|&eu| {
                let (a, z) = edge_uv_ends(&k, &mut b, eu).unwrap();
                a.y != z.y
            }) else {
                continue;
            };
            let (mut a, mut z) = edge_uv_ends(&k, &mut b, eu).unwrap();
            a.x = surface.natural_uv_domain_if_built().max().x;
            z.x = a.x;
            if eu1::orientation(&b, eu).unwrap() == OrientType::Opposite {
                core::mem::swap(&mut a, &mut z);
            }
            a.y += 0.001;
            z.y += 0.001;
            b.edgeuse_mut(eu).unwrap().uv_trim_curve = Some(uv_line([a.x, a.y], [z.x, z.y]));
            assert_eq!(
                check_loop(&k, &mut b, &surface, l, 1e-5, None).unwrap(),
                0,
                "widened vertices cover the 3D gap"
            );
            set_vertex_tolerances(&mut b, false);
            assert_eq!(
                check_loop(&k, &mut b, &surface, l, 1e-5, None).unwrap(),
                3,
                "own vertex tolerances: the 3D gap is reported"
            );
            set_vertex_tolerances(&mut b, true);
            checked += 1;
        }
        assert!(checked > 0);
    }

    #[test]
    fn min_and_type() {
        assert_eq!(min(1.0, 2.0), 1.0);
        assert_eq!(min(2.0, 1.0), 1.0);
        assert_eq!(class_type(), 12225);
    }

    #[test]
    fn iso_curves() {
        let k = &Kernel::default();
        let c = uv_line([0.25, 0.0], [0.25, 1.0]);
        assert_eq!(is_iso_curve(k, &c).unwrap(), Some((SurfParamType::U, 0.25)));
        assert!(is_iso_curve_at(&c, SurfParamType::U, 0.25, 1e-6).unwrap());
        assert!(!is_iso_curve_at(&c, SurfParamType::V, 0.25, 1e-6).unwrap());
        let d = uv_line([0.0, 0.0], [1.0, 1.0]);
        assert_eq!(is_iso_curve(k, &d).unwrap(), None);
    }

    #[test]
    fn mirror_reflects_coordinate() {
        let k = Kernel::default();
        let mut c = uv_line([0.0, 0.1], [0.0, 0.9]);
        mirror_curve(&k, &mut c, SurfParamType::U, 0.0, 1.0, 0.0).unwrap();
        let e = c.ends(&k).unwrap();
        assert!((e.start.x - 1.0).abs() < 1e-15);
        assert!((e.end.y - 0.9).abs() < 1e-15);
    }

    #[test]
    fn mirror_rational_keeps_euclidean_control_points() {
        let k = Kernel::default();
        for side in [SurfParamType::U, SurfParamType::V] {
            for (low, high) in [(0.0, 2.0), (-1.5, 0.75)] {
                let mut fixture = mirror_rational_fixture_curve();
                assert_mirror_rational(&k, &mut fixture, side, low, high);
                assert_mirror_rational_analytic(&k, side, low, high);
            }
        }
    }

    #[test]
    fn mirror_rational_middle_point_closed_form() {
        // Canonical middle x is 0.5/w (w = 1/sqrt(2)), so reflecting about x = 1 gives
        // 2 - 0.5/w = 2 - sqrt(2)/2 and y stays 0.5/w = sqrt(2)/2. Upstream's second
        // division by w gave (2 - 0.5/w)/w = 1.828... and 0.5/w^2 = 1 (WR-98).
        let k = Kernel::default();
        let mut c = mirror_rational_fixture_curve();
        mirror_curve(&k, &mut c, SurfParamType::U, 0.0, 2.0, 0.0).unwrap();
        let after = bspline_of(&c).unwrap().canonical().unwrap();
        assert_close(
            after.control_points[1].x,
            2.0 - core::f64::consts::FRAC_1_SQRT_2,
            "middle x",
        );
        assert_close(
            after.control_points[1].y,
            core::f64::consts::FRAC_1_SQRT_2,
            "middle y",
        );
    }

    #[test]
    fn mirror_rational_twice_is_the_identity() {
        let k = Kernel::default();
        let mut c = mirror_rational_fixture_curve();
        let ts = [0.0, 0.25, 0.5, 0.75, 1.0];
        let original: Vec<Point3> = ts
            .iter()
            .map(|&t| c.evaluate_point(&k, t).unwrap())
            .collect();
        for _ in 0..2 {
            mirror_curve(&k, &mut c, SurfParamType::U, -1.5, 0.75, 0.0).unwrap();
        }
        for (&t, want) in ts.iter().zip(&original) {
            let got = c.evaluate_point(&k, t).unwrap();
            for i in 0..3 {
                assert_close(
                    got.component(i),
                    want.component(i),
                    &format!("t={t} component {i}"),
                );
            }
        }
    }

    #[test]
    fn mirror_non_rational_reflects_control_points() {
        let k = Kernel::default();
        // V about [-0.5, 1.5]: v' = 1.5 - (v + 0.5) = 1 - v.
        let mut a = uv_line([0.1, 0.2], [0.9, 0.8]);
        let knots = bspline_of(&a).unwrap().canonical().unwrap().knots;
        mirror_curve(&k, &mut a, SurfParamType::V, -0.5, 1.5, 0.0).unwrap();
        let ca = bspline_of(&a).unwrap().canonical().unwrap();
        assert!(ca.weights.is_empty());
        assert_eq!(ca.knots, knots);
        let want = [[0.1, 0.8], [0.9, 0.2]];
        assert_eq!(ca.control_points.len(), want.len());
        for (index, (got, want)) in ca.control_points.iter().zip(want).enumerate() {
            for (i, w) in want.into_iter().enumerate() {
                assert_close(got.component(i), w, &format!("line point {index} [{i}]"));
            }
        }

        // A rational curve whose weights are all 1: U about [0, 2], u' = 2 - u.
        // `N_Iges126Crv` makes a curve non-rational when every weight is equal, so it
        // comes back non-rational.
        let pw = vec![
            CPoint::new(0.1, 0.2, NOZ, 1.0),
            CPoint::new(0.9, 0.8, NOZ, 1.0),
        ];
        let nl = NlCurve::new(pw, 1, vec![0.0, 0.0, 1.0, 1.0]).unwrap();
        let mut c = Curve::from(BSplineCurve::from_nurb(nl, 2, false));
        mirror_curve(&k, &mut c, SurfParamType::U, 0.0, 2.0, 0.0).unwrap();
        let cc = bspline_of(&c).unwrap().canonical().unwrap();
        assert!(cc.weights.is_empty());
        let want = [[1.9, 0.2], [1.1, 0.8]];
        assert_eq!(cc.control_points.len(), want.len());
        for (index, (got, want)) in cc.control_points.iter().zip(want).enumerate() {
            for (i, w) in want.into_iter().enumerate() {
                assert_close(
                    got.component(i),
                    w,
                    &format!("unit-weight point {index} [{i}]"),
                );
            }
        }
    }

    /// #16998 review: a closed curve through a touching vertex is not collapsed, so both
    /// its ends stay candidates there and the turn-order rule picks between them. A
    /// 4 x 4 square and, inside it, a closed counterclockwise triangle (one degree-1
    /// curve `(0,0) -> (2,1) -> (1,2) -> (0,0)`) touching its corner (0, 0). Arriving at
    /// the corner along the square's left side, the next ray counterclockwise is the
    /// triangle's end, so the triangle runs backwards (clockwise, a hole touching the
    /// outline) and the loop goes on to the square's bottom side: one loop of five.
    /// Excluding the closed curve's end (a guard on its end points alone) ran it
    /// forwards, `Same`, in all 96 of these orders. Every order whose first curve is not
    /// the triangle is checked against main's result (the triangle first starts its own
    /// loop).
    #[test]
    fn closed_curve_at_the_vertex_keeps_the_turn_order() {
        let k = Kernel::default();
        let tri = [
            [0.0, 0.0, 0.0],
            [2.0, 1.0, 0.0],
            [1.0, 2.0, 0.0],
            [0.0, 0.0, 0.0],
        ];
        let pw = tri
            .iter()
            .map(|p| CPoint::new(p[0], p[1], p[2], NOW))
            .collect();
        let nl = NlCurve::new(pw, 1, vec![0.0, 0.0, 1.0, 2.0, 3.0, 3.0]).unwrap();
        let cs = [
            line3([0.0, 0.0, 0.0], [4.0, 0.0, 0.0]),
            line3([4.0, 0.0, 0.0], [4.0, 4.0, 0.0]),
            line3([4.0, 4.0, 0.0], [0.0, 4.0, 0.0]),
            line3([0.0, 4.0, 0.0], [0.0, 0.0, 0.0]),
            Curve::from(BSplineCurve::from_nurb(nl, 3, false)),
        ];
        let mut orders = vec![vec![]];
        for _ in 0..5 {
            let mut next = Vec::new();
            for o in &orders {
                for i in 0..5usize {
                    if !o.contains(&i) {
                        let mut v: Vec<usize> = o.clone();
                        v.push(i);
                        next.push(v);
                    }
                }
            }
            orders = next;
        }
        let mut checked = 0;
        for o in orders.iter().filter(|o| o[0] != 4) {
            let input: Vec<Curve> = o.iter().map(|&i| cs[i].clone()).collect();
            let r = order_curves_into_loops(&k, &input, 1e-6).unwrap();
            assert!(r.status().is_ok(), "order {o:?}");
            assert_eq!(r.loop_counts, vec![5], "order {o:?}");
            let seq: Vec<usize> = r.ordered.iter().map(|&i| o[i]).collect();
            let want: Vec<usize> = (0..5).map(|n| (o[0] + n) % 5).collect();
            assert_eq!(seq, want, "order {o:?}");
            for (&c, &orient) in seq.iter().zip(&r.orients) {
                let expect = if c == 4 {
                    OrientType::Opposite
                } else {
                    OrientType::Same
                };
                assert_eq!(orient, expect, "order {o:?}, curve {c}");
            }
            checked += 1;
        }
        assert_eq!(checked, 96);
    }

    /// #17033: the partial cone profile with a top line shorter than the tolerance. Its
    /// side, top and axis ends all meet at the top vertex; going on round that vertex
    /// must run the collapsed top line forwards (from its start), not backwards from its
    /// end. Backwards, the profile face made the sweep report the axis inside the face
    /// (1025) instead of the degenerate swept face (1007, UB-215).
    #[test]
    fn issue_17033_collapsed_curve_at_the_vertex_runs_forwards() {
        let k = Kernel::default();
        for top in [1e-9, 1e-7, 9.9e-7] {
            // as `create_partial_cone` builds it: side, base, axis, top
            let cs = vec![
                line3([1.0, 0.0, 0.0], [top, 0.0, 1.0]),
                line3([0.0, 0.0, 0.0], [1.0, 0.0, 0.0]),
                line3([0.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
                line3([top, 0.0, 1.0], [0.0, 0.0, 1.0]),
            ];
            for tol in [1e-6, 1e-5] {
                let r = order_curves_into_loops(&k, &cs, tol).unwrap();
                assert!(r.status().is_ok(), "top {top}, tol {tol}");
                assert_eq!(r.loop_counts, vec![4], "top {top}, tol {tol}");
                assert_eq!(r.ordered, vec![0, 3, 2, 1], "top {top}, tol {tol}");
                assert_eq!(
                    r.orients,
                    vec![
                        OrientType::Same,
                        OrientType::Same,
                        OrientType::Opposite,
                        OrientType::Same
                    ],
                    "top {top}, tol {tol}"
                );
            }
            let mut kk = Kernel::default();
            let e = crate::primitive::api_primitives::create_partial_cone(
                &mut kk,
                Point3::new(0.0, 0.0, 0.0),
                1.0,
                top,
                1.0,
                0.0,
                90.0,
            )
            .unwrap_err();
            // the goldens record this refusal as 1007 (`SolidError::InvalidInput`), as
            // upstream's degenerate swept face; run backwards it was 1025, axis inside face
            assert!(
                matches!(e, SolidError::InvalidInput { .. })
                    && e.to_string().contains("degenerates to a curve or point"),
                "top {top}: {e}"
            );
        }
    }

    /// #25850: a closed loop with ~1 um diagonal corner steps (shorter than `tol_3d`) whose
    /// outward step bends past the continuation's leaving angle. Before, `next_round_the_vertex`
    /// jumped from the arriving curve directly to the continuation at the step's far end,
    /// leaving the step orphaned as a collinear single-curve loop (`LoopWithoutNormal`).
    /// Every cyclic rotation (including starting on the short step), reversed short-step
    /// orientation, a chain of two consecutive sub-tolerance steps, and two loops touching at a
    /// corner with a sub-tolerance step on one loop must all order into valid closed loops.
    #[test]
    fn issue_25850_outward_sub_tolerance_step_stays_in_loop_for_any_order_and_orientation() {
        let k = Kernel::default();
        let tol = 1e-5;
        let pi = std::f64::consts::PI;
        let half_pi = std::f64::consts::FRAC_PI_2;
        let dy = 2.1739e-7;
        let pts = [
            [490.8, -pi, 0.0],
            [490.8, -half_pi, 0.0],
            [490.55, -half_pi, 0.0],
            [490.549_999, -half_pi + dy, 0.0],
            [0.250_001, -half_pi + dy, 0.0],
            [0.25, -half_pi, 0.0],
            [0.0, -half_pi, 0.0],
            [0.0, -pi, 0.0],
        ];
        let base: Vec<Curve> = (0..pts.len())
            .map(|i| line3(pts[i], pts[(i + 1) % pts.len()]))
            .collect();

        // Every cyclic starting rotation (including starting on either 1 um step) and both
        // forward and reversed orientations of the two 1 um steps close as one 8-curve loop.
        for flip_steps in [false, true] {
            let mut cs = base.clone();
            if flip_steps {
                cs[2] = line3(pts[3], pts[2]);
                cs[4] = line3(pts[5], pts[4]);
            }
            for rot in 0..cs.len() {
                let rotated: Vec<Curve> = (0..cs.len())
                    .map(|i| cs[(i + rot) % cs.len()].clone())
                    .collect();
                let r = order_curves_into_loops(&k, &rotated, tol).unwrap();
                assert!(r.status().is_ok(), "flip={flip_steps} rot={rot}");
                assert_eq!(r.loop_counts, vec![8], "flip={flip_steps} rot={rot}");
                assert!((r.plane_normal.z.abs() - 1.0).abs() < 1e-12);
            }
        }

        // A chain of two consecutive sub-tolerance outward steps stays in one loop.
        let chain_pts = [
            [10.0, 0.0, 0.0],
            [10.0, 1.0, 0.0],
            [5.0, 1.0, 0.0],
            [4.999_999, 1.0 + 3e-7, 0.0],
            [4.999_998, 1.0 + 5e-7, 0.0],
            [0.0, 1.0 + 5e-7, 0.0],
            [0.0, 0.0, 0.0],
        ];
        let chain: Vec<Curve> = (0..chain_pts.len())
            .map(|i| line3(chain_pts[i], chain_pts[(i + 1) % chain_pts.len()]))
            .collect();
        for rot in 0..chain.len() {
            let rotated: Vec<Curve> = (0..chain.len())
                .map(|i| chain[(i + rot) % chain.len()].clone())
                .collect();
            let r = order_curves_into_loops(&k, &rotated, tol).unwrap();
            assert!(r.status().is_ok(), "chain rot={rot}");
            assert_eq!(r.loop_counts, vec![7], "chain rot={rot}");
        }

        // Two squares touching at the origin where the second square has a 1 um step leaving
        // from the shared corner still close as two disjoint loops (4 edges and 5 edges).
        let touching = vec![
            line3([-10.0, -10.0, 0.0], [0.0, -10.0, 0.0]),
            line3([0.0, -10.0, 0.0], [0.0, 0.0, 0.0]),
            line3([0.0, 0.0, 0.0], [-10.0, 0.0, 0.0]),
            line3([-10.0, 0.0, 0.0], [-10.0, -10.0, 0.0]),
            line3([0.0, 0.0, 0.0], [1e-6, 2e-7, 0.0]),
            line3([1e-6, 2e-7, 0.0], [10.0, 2e-7, 0.0]),
            line3([10.0, 2e-7, 0.0], [10.0, 10.0, 0.0]),
            line3([10.0, 10.0, 0.0], [0.0, 10.0, 0.0]),
            line3([0.0, 10.0, 0.0], [0.0, 0.0, 0.0]),
        ];
        let r = order_curves_into_loops(&k, &touching, tol).unwrap();
        assert!(r.status().is_ok());
        let mut counts = r.loop_counts.clone();
        counts.sort_unstable();
        assert_eq!(counts, vec![4, 5], "counts={:?}", r.loop_counts);
    }

    /// solidcore#3659: a sketch region with an outline and a sliver hole, a triangle 20
    /// long and 3e-6 wide, extruded from a sketch 10 mm above the origin. A loop whose
    /// last curve ends 5e-6 from where its first starts closes (under the tolerance);
    /// that miss must not tip the plane, wherever the plane lies, and a sliver whose
    /// apex sits 5e-6 off the plane must not tip it either.
    #[test]
    fn issue_3659_sliver_holes_do_not_tip_the_plane() {
        let k = Kernel::default();
        let tol = 1e-5;
        let outline = |z: f64| {
            vec![
                line3([-100.0, -100.0, z], [100.0, -100.0, z]),
                line3([100.0, -100.0, z], [100.0, 100.0, z]),
                line3([100.0, 100.0, z], [-100.0, 100.0, z]),
                line3([-100.0, 100.0, z], [-100.0, -100.0, z]),
            ]
        };

        // The sliver's last curve ends at (60, 20 + 5e-6, z), 5e-6 in y from its first
        // curve's start (60, 20, z). Every point lies on the plane `z`, so about each
        // loop's first point every difference has a z of exactly 0, every cross
        // product an x and y of exactly 0, and so has the normal, at any height.
        for z in [0.0, 10.0, 1.0e4] {
            let mut cs = outline(z);
            cs.extend([
                line3([60.0, 20.0, z], [80.0, 20.0, z]),
                line3([80.0, 20.0, z], [70.0, 20.0 + 3e-6, z]),
                line3([70.0, 20.0 + 3e-6, z], [60.0, 20.0 + 5e-6, z]),
            ]);
            let r = order_curves_into_loops(&k, &cs, tol).unwrap();
            assert!(r.status().is_ok(), "z={z}: {:?}", r.status());
            assert_eq!(r.loop_counts, vec![4, 3], "z={z}");
            let n = r.plane_normal;
            assert!(n.x == 0.0 && n.y == 0.0 && n.z.abs() == 1.0, "z={z}: {n:?}");
        }

        // The sliver's apex is 5e-6 above the plane. Its area vector, doubled, is
        // (b - a) x (c - a) = (20, 0, 0) x (10, 3e-6, 5e-6) = (0, -1e-4, 6e-5), of
        // length under 1.2e-4, against the outline's (0, 0, 2 * 200 * 200). Each of the
        // 14 point pairs adds terms of at most 2 * 200 * 200, so each sum rounds by at
        // most 14 * 14 * 8e4 * EPSILON, and the plane tips by at most
        // (1e-4 + rounding) / (8e4 - 1.2e-4 - rounding). The same holds with the
        // sliver listed first, as the first loop that starts the sum.
        let sliver = [
            line3([60.0, 20.0, 10.0], [80.0, 20.0, 10.0]),
            line3([80.0, 20.0, 10.0], [70.0, 20.0 + 3e-6, 10.0 + 5e-6]),
            line3([70.0, 20.0 + 3e-6, 10.0 + 5e-6], [60.0, 20.0, 10.0]),
        ];
        let rounding = 14.0 * 14.0 * 8.0e4 * f64::EPSILON;
        let bound = (1e-4 + rounding) / (8.0e4 - 1.2e-4 - rounding);
        for (cs, counts) in [
            ([outline(10.0), sliver.to_vec()].concat(), vec![4, 3]),
            ([sliver.to_vec(), outline(10.0)].concat(), vec![3, 4]),
        ] {
            let r = order_curves_into_loops(&k, &cs, tol).unwrap();
            assert!(r.status().is_ok(), "{:?}", r.status());
            assert_eq!(r.loop_counts, counts);
            let n = r.plane_normal;
            assert!(
                (n.x * n.x + n.y * n.y).sqrt() <= bound,
                "{counts:?}: {n:?} tips more than {bound}"
            );
        }
    }

    /// solidcore#3659: two loops of different areas at a small angle, a 10 x 10 square
    /// on `z = 0` and a 20 x 20 square tilted by `t` about the x axis. Their doubled
    /// area vectors are `(0, 0, 200)` and `800 (0, -sin t, cos t)`, so the plane's
    /// normal is along their sum `(0, -4 sin t, 1 + 4 cos t)`, tipped by about `0.8 t`
    /// (the mean of the unit normals tips by `t / 2`, the larger loop alone by `t`, the
    /// first loop alone not at all).
    #[test]
    fn issue_3659_loops_count_by_their_area() {
        let k = Kernel::default();
        let t: f64 = 1e-4;
        let (s, c) = det::sin_cos(t);
        let tilted = |y: f64, x: f64| [x, y * c, y * s];
        let cs = vec![
            line3([0.0, 0.0, 0.0], [10.0, 0.0, 0.0]),
            line3([10.0, 0.0, 0.0], [10.0, 10.0, 0.0]),
            line3([10.0, 10.0, 0.0], [0.0, 10.0, 0.0]),
            line3([0.0, 10.0, 0.0], [0.0, 0.0, 0.0]),
            line3(tilted(-10.0, 20.0), tilted(-10.0, 40.0)),
            line3(tilted(-10.0, 40.0), tilted(10.0, 40.0)),
            line3(tilted(10.0, 40.0), tilted(10.0, 20.0)),
            line3(tilted(10.0, 20.0), tilted(-10.0, 20.0)),
        ];
        let r = order_curves_into_loops(&k, &cs, 1e-5).unwrap();
        assert!(r.status().is_ok(), "{:?}", r.status());
        assert_eq!(r.loop_counts, vec![4, 4]);
        let want = Vec3::new(0.0, -4.0 * s, 1.0 + 4.0 * c);
        let want = want * (1.0 / want.length());
        let n = r.plane_normal * r.plane_normal.z.signum();
        // The corners are rounded by at most 40 * EPSILON, which moves each doubled
        // area by at most its perimeter, 80, times that; the sums round by at most
        // sqrt(3) gamma(16 + 2 + 4) times the sum of |d1| |d2| over the 16 terms, each
        // under 30 * 30. Against the sum's length, over 900, the normal turns by at
        // most their sum over 900, and the unit vector by at most twice that.
        let corners = 2.0 * 80.0 * 40.0 * f64::EPSILON;
        let sums = 3.0_f64.sqrt() * crate::nurbs::math::gamma(22) * 16.0 * 900.0;
        let bound = 2.0 * (corners + sums) / 900.0;
        assert!((n - want).length() <= bound, "{n:?} against {want:?}");
    }

    /// solidcore#3659: two squares of side 7e76 on `z = 0`. Each term of their area sum
    /// is finite, and so is the sum, about 2e154 long, but its squared length is not; the
    /// normal is still the sum's direction, exactly `(0, 0, 1)` (every term's x and y
    /// are exactly 0), not a zero vector refused as `NoCurveGiven`.
    #[test]
    fn issue_3659_an_area_sum_past_the_square_root_of_max_keeps_its_direction() {
        let k = Kernel::default();
        let s = 7e76;
        let square = |x: f64| {
            vec![
                line3([x, 0.0, 0.0], [x + s, 0.0, 0.0]),
                line3([x + s, 0.0, 0.0], [x + s, s, 0.0]),
                line3([x + s, s, 0.0], [x, s, 0.0]),
                line3([x, s, 0.0], [x, 0.0, 0.0]),
            ]
        };
        let cs = [square(0.0), square(2.0 * s)].concat();
        let r = order_curves_into_loops(&k, &cs, 1e-5).unwrap();
        assert_eq!(r.loop_counts, vec![4, 4]);
        let n = r.plane_normal;
        assert!(n.x == 0.0 && n.y == 0.0 && n.z.abs() == 1.0, "{n:?}");
    }

    /// solidcore#3659: loops with no area between them keep upstream's plane. Each loop
    /// runs from `P` to `Q` and back to 5e-6 past `P` along the line `y = z` on
    /// `x = 10` (and on `x = 20`). Every difference about the first point is `(0, a, a)`,
    /// so every cross product, and the sum, is exactly zero; the plane is then
    /// upstream's, square to y, which the lines leave, so they are refused as off it.
    /// (Upstream's Newell sum of a loop is `(-2.5e-11, -20 * 5e-6, 0)` on `x = 10` and
    /// `(-2.5e-11, -40 * 5e-6, 0)` on `x = 20`: its x is under 1e-6 of its length.)
    #[test]
    fn issue_3659_loops_without_area_keep_upstreams_plane() {
        let k = Kernel::default();
        let mut cs = Vec::new();
        for x in [10.0, 20.0] {
            cs.push(line3([x, 0.0, 0.0], [x, 10.0, 10.0]));
            cs.push(line3([x, 10.0, 10.0], [x, 5e-6, 5e-6]));
        }
        let r = order_curves_into_loops(&k, &cs, 1e-5).unwrap();
        assert_eq!(r.loop_counts, vec![2, 2]);
        assert!(r.closed && !r.on_plane, "{:?}", r.status());
        let n = r.plane_normal;
        assert!(n.x.abs() < 1e-6 && n.z.abs() < 1e-6, "{n:?}");
    }

    /// Issue #32151: a single-loop off-origin sliver with a sub-tolerance endpoint gap
    /// must use the origin-invariant chord area sum instead of upstream's Newell sum
    /// about the origin. On `z = c`, the 5e-6 gap in y adds `-2 c * 5e-6` to Newell's x
    /// component, tilting the 7 x 1e-4 triangle off +Z at `z = 21` and `z = 1e4`; about
    /// the loop's first point every term lies strictly along Z.
    #[test]
    fn issue_32151_single_loop_off_origin_sliver_keeps_plane_normal() {
        let k = Kernel::default();
        let tol = 1e-5;
        for z in [0.0, 0.01, 21.0, 1.0e4, 1.0e6] {
            let cs = vec![
                line3([0.0, 0.0, z], [7.0, 0.0, z]),
                line3([7.0, 0.0, z], [7.0, 1e-4, z]),
                line3([7.0, 1e-4, z], [0.0, 5e-6, z]),
            ];
            let r = order_curves_into_loops(&k, &cs, tol).unwrap();
            assert!(r.closed && r.on_plane, "z={z}: {:?}", r.status());
            assert_eq!(r.loop_counts, vec![3], "z={z}");
            let n = r.plane_normal;
            assert!(n.x == 0.0 && n.y == 0.0 && n.z.abs() == 1.0, "z={z}: {n:?}");
        }
    }

    /// Issue #32151: when a single off-origin sliver's Newell sum about the origin
    /// cancels to zero across its sub-tolerance gap (here `(-0.0133 + 0.0133) = 0`),
    /// the origin-invariant chord area sum still yields its exact plane normal.
    #[test]
    fn issue_32151_single_loop_sliver_where_newell_cancels_keeps_plane_normal() {
        let k = Kernel::default();
        let tol = 1e-5;
        let cs = vec![
            line3([0.0, -73.5, 0.0], [0.0, -66.5, 0.0]),
            line3([0.0, -66.5, 0.0], [-1e-4, -66.5, 0.0]),
            line3([-1e-4, -66.5, 0.0], [-5e-6, -73.5, 0.0]),
        ];
        let r = order_curves_into_loops(&k, &cs, tol).unwrap();
        assert!(r.closed && r.on_plane, "{:?}", r.status());
        assert_eq!(r.loop_counts, vec![3]);
        let n = r.plane_normal;
        assert!(n.x == 0.0 && n.y == 0.0 && n.z.abs() == 1.0, "{n:?}");
    }

    /// Issue #32151: single loops without area about their first point keep upstream's
    /// plane/status (non-zero Newell sum gives `closed && !on_plane`, and a loop with
    /// neither Newell normal nor chord area still returns `LoopWithoutNormal`).
    #[test]
    fn issue_32151_single_loop_without_area_keeps_upstreams_plane_or_refusal() {
        let k = Kernel::default();
        let collinear_off_origin = vec![
            line3([10.0, 0.0, 0.0], [10.0, 10.0, 10.0]),
            line3([10.0, 10.0, 10.0], [10.0, 5e-6, 5e-6]),
        ];
        let r = order_curves_into_loops(&k, &collinear_off_origin, 1e-5).unwrap();
        assert_eq!(r.loop_counts, vec![2]);
        assert!(r.closed && !r.on_plane, "{:?}", r.status());
        let n = r.plane_normal;
        assert!(n.x.abs() < 1e-6 && n.z.abs() < 1e-6, "{n:?}");

        let zero_area_at_origin = vec![
            line3([0.0, 0.0, 0.0], [10.0, 0.0, 0.0]),
            line3([10.0, 0.0, 0.0], [0.0, 0.0, 0.0]),
        ];
        let err = order_curves_into_loops(&k, &zero_area_at_origin, 1e-5).unwrap_err();
        assert_eq!(
            err.topology_failure(),
            Some(&TopologyFailure::LoopWithoutNormal),
            "unexpected error: {err:?}"
        );
    }

    /// Issue #32151: an open single chain must not be closed implicitly via `loop_area`;
    /// it keeps upstream's Newell normal and `LoopWithoutNormal` refusal.
    #[test]
    fn issue_32151_open_single_chain_keeps_upstreams_normal_and_refusal() {
        let k = Kernel::default();
        let open_l_at_origin = vec![
            line3([0.0, 0.0, 0.0], [10.0, 0.0, 0.0]),
            line3([10.0, 0.0, 0.0], [10.0, 10.0, 0.0]),
        ];
        let err = order_curves_into_loops(&k, &open_l_at_origin, 1e-5).unwrap_err();
        assert_eq!(
            err.topology_failure(),
            Some(&TopologyFailure::LoopWithoutNormal),
            "unexpected error: {err:?}"
        );

        let open_off_origin = vec![
            line3([100.0, 0.0, 50.0], [100.0, 10.0, 50.0]),
            line3([100.0, 10.0, 50.0], [100.0, 10.0, 60.0]),
        ];
        let r = order_curves_into_loops(&k, &open_off_origin, 1e-5).unwrap();
        assert!(!r.closed, "{:?}", r.status());
        assert_eq!(r.loop_counts, vec![2]);
        let n = r.plane_normal;
        assert!(
            n.x.abs() < 0.99,
            "open chain must keep upstream's Newell normal instead of closing to base: {n:?}"
        );
    }

    #[test]
    fn square_orders_into_one_loop() {
        let k = Kernel::default();
        let cs = vec![
            line3([0.0, 0.0, 0.0], [1.0, 0.0, 0.0]),
            line3([1.0, 1.0, 0.0], [1.0, 0.0, 0.0]),
            line3([1.0, 1.0, 0.0], [0.0, 1.0, 0.0]),
            line3([0.0, 1.0, 0.0], [0.0, 0.0, 0.0]),
        ];
        let r = order_curves_into_loops(&k, &cs, 1e-6).unwrap();
        assert!(r.status().is_ok());
        assert_eq!(r.loop_counts, vec![4]);
        assert_eq!(r.ordered, vec![0, 1, 2, 3]);
        assert_eq!(
            r.orients,
            vec![
                OrientType::Same,
                OrientType::Opposite,
                OrientType::Same,
                OrientType::Same
            ]
        );
        assert!((r.plane_normal.z.abs() - 1.0).abs() < 1e-12);

        let mut ordered = r.ordered.clone();
        let mut counts = r.loop_counts.clone();
        let mut orients = r.orients.clone();
        let mut n = r.plane_normal;
        let outer = find_outer_loops(
            &k,
            &cs,
            &mut ordered,
            &mut counts,
            &mut orients,
            &mut n,
            1e-6,
        )
        .unwrap();
        assert_eq!(outer, vec![1]);
        assert_eq!(counts, vec![4]);
    }

    #[test]
    fn open_curves_are_reported() {
        let k = Kernel::default();
        let cs = vec![line3([0.0, 0.0, 0.0], [1.0, 0.0, 0.0])];
        let r = order_curves_into_loops(&k, &cs, 1e-6);
        // a single open line: its loop normal does not unitize
        assert!(r.is_err() || r.unwrap().status().is_err());
    }

    /// WR-97: a curve without NURB, whose `GetCanonical` fails, is an error, not an iso
    /// curve as upstream counts it.
    #[test]
    fn wr97_nurb_less_bspline_curve_is_an_error() {
        for empty in [
            Curve::from(BSplineCurve::new(2)),
            Curve::from(BSplineCurve::default()),
        ] {
            for side in [SurfParamType::U, SurfParamType::V] {
                for (low, tol_2d) in [(0.0, 0.0), (-12.5, 1e-6), (360.0, 1e-3)] {
                    let err = is_iso_curve_at(&empty, side, low, tol_2d)
                        .expect_err("a failing GetCanonical must propagate (WR-97)");
                    assert_eq!(err.sm_status(), Some(crate::error::SM_ERR));
                }
            }
        }
    }

    #[test]
    fn wr97_valid_iso_non_iso_and_non_bspline_curves_unchanged() {
        let k = Kernel::default();

        let iso_u = uv_line([0.25, -1.0], [0.25, 2.0]);
        let diag = uv_line([0.0, 0.0], [1.0, 1.0]);
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let rational_iso_v = Curve::from(BSplineCurve::from_nurb(
            NlCurve::new(
                vec![
                    CPoint::new(0.0, -0.5, NOZ, 1.0),
                    CPoint::new(w * 0.5, w * -0.5, NOZ, w),
                    CPoint::new(1.0, -0.5, NOZ, 1.0),
                ],
                2,
                vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            )
            .unwrap(),
            2,
            false,
        ));
        // Endpoints share v = 0, while the middle Euclidean control point has v = 0.5 / w.
        let bent_v = mirror_rational_fixture_curve();

        for (curve, side, low, tol_2d, want) in [
            (&iso_u, SurfParamType::U, 0.25, 1e-6, true),
            (&iso_u, SurfParamType::U, 0.25 + 5e-7, 1e-6, true),
            (&iso_u, SurfParamType::U, 0.25 + 2e-6, 1e-6, false),
            (&iso_u, SurfParamType::V, 0.25, 1e-6, false),
            (&diag, SurfParamType::U, 0.5, 1e-6, false),
            (&rational_iso_v, SurfParamType::V, -0.5, 1e-12, true),
            (&rational_iso_v, SurfParamType::U, -0.5, 1e-6, false),
            (&bent_v, SurfParamType::V, 0.0, 1e-6, false),
        ] {
            assert_eq!(is_iso_curve_at(curve, side, low, tol_2d), Ok(want));
        }

        assert_eq!(is_iso_curve(&k, &iso_u), Ok(Some((SurfParamType::U, 0.25))));
        assert_eq!(
            is_iso_curve(&k, &rational_iso_v),
            Ok(Some((SurfParamType::V, -0.5)))
        );
        assert_eq!(is_iso_curve(&k, &diag), Ok(None));
        assert_eq!(is_iso_curve(&k, &bent_v), Ok(None));

        // A curve kind that is not an SmBSplineCurve is InvalidInput.
        let non_bspline = Curve::new(CurveKind::Conic(crate::curve::conic::Conic::default()));
        assert!(matches!(
            is_iso_curve_at(&non_bspline, SurfParamType::U, 0.0, 1e-6),
            Err(SolidError::InvalidInput { .. })
        ));
    }

    #[test]
    fn wr97_callers_reject_nurb_less_uv_curves() {
        let mut k = Kernel::default();

        // Build a closed cylindrical face and verify `is_iso_curve`,
        // `is_iso_curve_on_seam`, and `fix_backwards_outer_loop_on_seam`.
        let mut b = crate::topology::brep::p3::new_brep(&mut k, tol::USE_DEFAULT, tol::USE_DEFAULT)
            .unwrap();
        crate::primitive::primitive_creation::p1::analytic_rotational_sweep(
            &mut k,
            &mut b,
            &line3([2.0, 0.0, 0.0], [2.0, 0.0, 3.0]),
            Vec3::ZERO,
            Vec3::Z,
        )
        .unwrap();
        let (l, _) = b.loops().iter().next().unwrap();
        let f = b.loop_(l).unwrap().face;
        let surface = b.face(f).unwrap().surface.clone().unwrap();

        // `is_iso_curve` and `is_iso_curve_on_seam` fail at `ends()` with `SM_ERR` on
        // a NURB-less B-spline.
        let empty = Curve::from(BSplineCurve::new(2));
        assert_eq!(
            is_iso_curve(&k, &empty).unwrap_err().sm_status(),
            Some(crate::error::SM_ERR)
        );
        assert_eq!(
            is_iso_curve_on_seam(&k, &surface, &empty)
                .unwrap_err()
                .sm_status(),
            Some(crate::error::SM_ERR)
        );

        let eus = loop_edgeuses(&b, l).unwrap();
        let d = surface.natural_uv_domain_if_built();
        let (u0, u1, v0, v1) = (d.min().x, d.max().x, d.min().y, d.max().y);
        let corners = [
            ([u0, v1], [u0, v0]),
            ([u0, v0], [u1, v0]),
            ([u1, v0], [u1, v1]),
            ([u1, v1], [u0, v1]),
        ];
        let install_loop = |b: &mut Brep| {
            for (&eu, (mut a, mut z)) in eus.iter().zip(corners) {
                if eu1::orientation(b, eu).unwrap() == OrientType::Opposite {
                    core::mem::swap(&mut a, &mut z);
                }
                b.edgeuse_mut(eu).unwrap().uv_trim_curve = Some(uv_line(a, z));
            }
        };

        // 1. Misplaced seam iso-curve on `eus[0]` (`u1` instead of `u0`) is mirrored.
        install_loop(&mut b);
        let eu0 = eus[0];
        let (mut s0, mut e0) = ([u1, v1], [u1, v0]);
        if eu1::orientation(&b, eu0).unwrap() == OrientType::Opposite {
            core::mem::swap(&mut s0, &mut e0);
        }
        b.edgeuse_mut(eu0).unwrap().uv_trim_curve = Some(uv_line(s0, e0));
        assert!(fix_backwards_outer_loop_on_seam(&k, &mut b, f).unwrap());
        assert_eq!(check_loop(&k, &mut b, &surface, l, 1e-5, None).unwrap(), 0);

        // 2. Bowed curve with endpoints on `u1` reaches `is_iso_curve_at`
        // and is not mirrored because its interior control point leaves the seam.
        install_loop(&mut b);
        let bowed = Curve::from(BSplineCurve::from_nurb(
            NlCurve::new(
                vec![
                    CPoint::new(s0[0], s0[1], NOZ, NOW),
                    CPoint::new(0.5 * (u0 + u1), 0.5 * (v0 + v1), NOZ, NOW),
                    CPoint::new(e0[0], e0[1], NOZ, NOW),
                ],
                2,
                vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            )
            .unwrap(),
            2,
            false,
        ));
        b.edgeuse_mut(eu0).unwrap().uv_trim_curve = Some(bowed);
        assert!(!fix_backwards_outer_loop_on_seam(&k, &mut b, f).unwrap());

        // 3. NURB-less UV trim curve on `eu0` returns `SM_ERR`.
        b.edgeuse_mut(eu0).unwrap().uv_trim_curve = Some(Curve::from(BSplineCurve::new(2)));
        assert_eq!(
            fix_backwards_outer_loop_on_seam(&k, &mut b, f)
                .unwrap_err()
                .sm_status(),
            Some(crate::error::SM_ERR)
        );
    }

    #[test]
    fn order_curves_spatial_index_matches_linear_scan_with_ties_and_non_finite() {
        use crate::topology::brep::validation::spatial::SpatialIndex;
        let k = Kernel::default();

        // 1. Direct parity on `find_first_point_within_tol_indexed` across ties,
        //    near-tolerance distances, tiny underflow tolerances, and NaN/non-finite entries.
        let pts = vec![
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(1e-7, 0.0, 0.0),
            Point3::new(0.0, 1e-7, 0.0), // exact distance tie with index 1 from index 0
            Point3::new(-1e-7, 0.0, 0.0),
            Point3::new(1e-200, 0.0, 0.0), // sub-underflow distance from index 0
            Point3::new(10.0, 0.0, 0.0),
            Point3::new(f64::NAN, 0.0, 0.0),
            Point3::new(f64::INFINITY, 0.0, 0.0),
        ];
        let index = SpatialIndex::new(pts.iter().map(|&p| Some(Extent3d::from_point(p))));
        for target in 0..pts.len() {
            for tol in [
                -1.0,
                0.0,
                1e-300,
                1e-7,
                crate::geom::certified::next_up(1e-7),
                1e-5,
                1.0,
                1e60,
                f64::INFINITY,
                f64::NAN,
            ] {
                let linear = find_first_point_within_tol_indexed(&pts, target, tol, None).unwrap();
                let indexed =
                    find_first_point_within_tol_indexed(&pts, target, tol, Some(&index)).unwrap();
                assert_eq!(indexed, linear, "target={target} tol={tol}");
            }
        }

        // 2. Dense multi-loop curve set (>= ORDER_CURVES_SPATIAL_THRESHOLD = 32) including
        //    touching loops at a shared corner (ties + `next_round_the_vertex` turn order).
        let mut cs: Vec<Curve> = Vec::new();
        // 10 disjoint squares (40 curves) with mixed edge orientations, plus 2 touching squares
        // sharing the corner (0, 0, 0) (48 curves total > ORDER_CURVES_SPATIAL_THRESHOLD).
        let mut push_square = |x0: f64, y0: f64, s: f64, flip_odd: bool| {
            let p0 = [x0, y0, 0.0];
            let p1 = [x0 + s, y0, 0.0];
            let p2 = [x0 + s, y0 + s, 0.0];
            let p3 = [x0, y0 + s, 0.0];
            cs.push(line3(p0, p1));
            if flip_odd {
                cs.push(line3(p2, p1));
            } else {
                cs.push(line3(p1, p2));
            }
            cs.push(line3(p2, p3));
            if flip_odd {
                cs.push(line3(p0, p3));
            } else {
                cs.push(line3(p3, p0));
            }
        };
        push_square(0.0, 0.0, 1.0, false);
        push_square(-1.0, -1.0, 1.0, true); // touches first square at (0, 0, 0)
        for i in 0..10u32 {
            let x = 3.0 + 2.0 * f64::from(i);
            push_square(x, 0.0, 1.0, i % 2 == 1);
        }
        assert!(cs.len() >= ORDER_CURVES_SPATIAL_THRESHOLD);

        let r = order_curves_into_loops(&k, &cs, 1e-6).unwrap();
        assert!(r.closed && r.on_plane, "{:?}", r.status());
        assert_eq!(r.loop_counts, vec![4; 12]);
        assert_eq!(r.ordered.len(), cs.len());
        assert_eq!(r.orients.len(), cs.len());
        assert!((r.plane_normal.z.abs() - 1.0).abs() < 1e-12);

        // Verify `next_round_the_vertex` at the touching vertex (0, 0, 0) agrees between
        // linear and indexed scans across every arriving end at that vertex.
        let mut ends = Vec::with_capacity(cs.len() * 2);
        for c in &cs {
            let iv = c.natural_interval();
            ends.push(eval_point(&k, c, iv.min()).unwrap());
            ends.push(eval_point(&k, c, iv.max()).unwrap());
        }
        let end_index = SpatialIndex::new(ends.iter().map(|&p| Some(Extent3d::from_point(p))));
        let turn_normal = loops_turn_normal(&k, &cs, r.curves_box.sphere_bound().center).unwrap();
        let seen = vec![false; cs.len()];
        for arrive in 0..ends.len() {
            let found = find_first_point_within_tol_indexed(&ends, arrive, 1e-6, None)
                .unwrap()
                .unwrap();
            let close = (arrive / 8) * 8;
            let naive_next = next_round_the_vertex(
                &k,
                &cs,
                &ends,
                &seen,
                turn_normal,
                arrive,
                close,
                1e-6,
                found,
                None,
            )
            .unwrap();
            let indexed_next = next_round_the_vertex(
                &k,
                &cs,
                &ends,
                &seen,
                turn_normal,
                arrive,
                close,
                1e-6,
                found,
                Some(&end_index),
            )
            .unwrap();
            assert_eq!(indexed_next, naive_next, "arrive={arrive}");
        }
    }
}
