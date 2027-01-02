//! `SmBrep` queries, tolerance and topology construction, notifications and the
//! geometry edits of plan unit `topology.brep_p2`.
//!
//! Upstream: `source/SMLib/src/SmBrep.cpp`, `source/SMLib/inc/SmBrep.h`.
//!
//! | Rust                         | Upstream                                  |
//! |------------------------------|-------------------------------------------|
//! | [`edgeuses`]                 | `SmBrep::GetEdgeuses`                     |
//! | [`shell_vertices`]           | `SmBrep::GetShellVertices`                |
//! | [`is_manifold_solid`]        | `SmBrep::IsManifoldSolid`                 |
//! | [`is_sheet`]                 | `SmBrep::IsSheet`                         |
//! | [`is_oriented_sheet`]        | `SmBrep::IsOrientedSheet`                 |
//! | [`min_edge_bbox_size`]       | `SmBrep::GetMinEdgeBBoxSize`              |
//! | [`set_tolerance`]            | `SmBrep::SetTolerance` (`SM_USE_OLDTOL`)  |
//! | [`rebuild_uv_trim_curves`]   | `SmBrep::RebuildUVTrimCurves`             |
//! | [`create_missing_uv_trim_curves`] | (not upstream) the kernel's own UV trim curve for every edge use on a face that holds none |
//! | [`refit_slipped_uv_trim_curves`] | (not upstream) a new fit for every UV trim curve that has slipped along its edge |
//! | [`check_and_fix_uv_trim_curves`] | `sm_CheckAndFixUVTrimCurves` (file static) |
//! | [`swap_uv`]                  | `SmBrep::SwapUV`                          |
//! | [`notify`], [`NotifyArg`], [`brep_ref`] | `SmBrep::Notify`               |
//! | [`RegionNotifyState`], [`region_only_key`] | (port helper) the notify state of a caller without attribute state |
//! | [`ArenaNotifyState`] | (port helper) the notify state of an arena-only caller (every object's record) |
//! | `add_to_spatial_tree` (private) | `sm_AddToSpatialTree`                  |
//! | `rm_from_spatial_tree` (private) | `sm_RmFromSpatialTree`                |
//! | [`delete_stale_caches`]      | `SmBrep::DeleteStaleCaches`               |
//! | [`point_from_solution`]      | `sm_GetPointFromSol` (file static)        |
//! | [`local_curve_sector`]       | `SmBrep::LocalCurveSector`                |
//! | [`ray_fire`], [`RayFireResult`] | `SmBrep::RayFire`                      |
//! | [`replace_surface`], [`OldSurface`] | `SmBrep::ReplaceSurface`           |
//! | [`replace_curve`]            | `SmBrep::ReplaceCurve`                    |
//! | [`make_shell_vertex_topology`] | `SmBrep::MakeShellVertexTopology`       |
//! | [`make_edge_vertex_topology`] | `SmBrep::MakeEdgeVertexTopology`         |
//! | [`make_edge_topology`]       | `SmBrep::MakeEdgeTopology`                |
//! | [`merge_curves_on_surface`], [`MergeCurvesObjects`], [`MergeCurvesOptions`], [`MergedCurves`] | `SmBrep::MergeCurvesOnSurface` |
//! | [`mate_lamina_edge_to_surface`] | `SmBrep::MateLaminaEdgeToSurface`      |
//!
//! Deviations: out-params become return values. `GetMinEdgeBBoxSize` returns the
//! smallest edge as `Option` (upstream leaves `rpEdge` unassigned when no edge
//! qualifies). `SmZoneTol3d` arguments are taken as the converted value (`fabs`, see
//! [`crate::geom::tol::zone_tol3d`]). Upstream dereferences of null (a manifold edge
//! without radial edge use or face use) return [`SolidError::InvalidInput`]. A loop
//! that keeps going after a failed status upstream (`RebuildUVTrimCurves`) stops at
//! the first [`SolidError::Unported`]. The B-rep cache (`SmCacheMgr` slot
//! `SM_OC_BREP`) is caller-held: [`notify`] edits the one in its `cache` slot (none:
//! no cache). No recursion. Input-driven loops are bounded by their inputs:
//! `MergeCurvesOnSurface`'s face queue only grows by the faces `MergeIntervals` creates
//! (each split adds faces to the finite B-rep), `MateLaminaEdgeToSurface` samples 21
//! points and scans the intersection curves once.
//!
//! Smaller deviations, none reachable as a difference today:
//! - `ReplaceSurface` edits `pTopFace = pOld->GetFace()` (`SmBrep.cpp:26316`), the owner of
//!   the face's surface, which can differ from `pFace` when faces share a surface upstream;
//!   in the arena model every face owns its own surface, so the port edits `f`.
//! - `ReplaceSurface`'s `SmFace::SetSurface` notifies `SM_NO_CHANGE_GEOMETRY` with the
//!   new and the old surface's identities issued by the caller's context
//!   ([`crate::topology::face::p1::set_surface_notified`]); a caller without a context
//!   (whose notifications reach no callback) passes null surfaces.
//! - `MakeShellVertexTopology` / `MakeEdgeVertexTopology` / `MakeEdgeTopology` add their
//!   records to the arenas as they link them, not all up front; `MakeEdgeTopology`'s
//!   `TransferChildrenTo` (the one shell call that can fail) runs before any new record
//!   exists, so upstream's `SmObjDelete` guards have nothing to undo. The merged end
//!   shell is deleted ([`shell::destroy`]), and a vertex shell's vertex use is deleted
//!   with its record (`delete pVU`).
//! - `MakeEdgeTopology`, joining a wire start shell to a faceuse end shell, moves the
//!   wires into the faceuse shell, puts it in the wire shell's place in the region and
//!   deletes the wire shell, where upstream moves every face use into the wire shell, the
//!   size of the body for each such edge a boolean makes (WR-585, fork
//!   tangency-labs/smlib@be8ac73).
//! - `MateLaminaEdgeToSurface` checks for the face's surface before the neighbour
//!   (lamina / seam) checks; upstream binds the surface only for `IsSeam`, so a face
//!   without surface there ends in the distance loop instead of
//!   [`SolidError::null_pointer`]. Its intersection UV curve must be a plain
//!   B-spline (`SM_CAST_PTR(SmBSplineCurve, ..)` also passes `SmLine` and the conics,
//!   which the port treats as the null cast); the extended mating surface is always a
//!   B-spline, so the intersector returns NURBS curves. A negative extension distance
//!   (`dSurfaceExtensionFactor < 0`) is [`SolidError::InvalidInput`] before
//!   `CreateExtendedSurface`, where upstream never returns
//!   (HANG-18).

use std::collections::BTreeMap;

use crate::curve::curve::p2::is_curve_class;
use crate::curve::curve::{p8::CurveIntersectOptions, Curve, CurveKind};
use crate::error::query::QueryFailure;
use crate::error::topology::TopologyFailure;
use crate::error::{
    ignore_status, native_failure, EntityRef, Failure, Result, SolidError, SM_ERR,
    SM_ERR_NULL_POINTER,
};
use crate::geom::a_object::{self, BREP_TYPE};
use crate::geom::attribute::{AttributeStore, ObjectKey};
use crate::geom::context::{MarkLock, ALL_MARKS};
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::extent3d::Extent3d;
use crate::geom::geom_utility::p2::ContinuityType;
use crate::geom::global_solver::{SolutionRequested, SolverOperation};
use crate::geom::object::{NotifyOperation, ObjectRef};
use crate::geom::solution_array::{Solution, SolutionType};
use crate::geom::tol::{zone_tol3d, ZONE_TOL_3D};
use crate::geom::tree::NodeGeomType;
use crate::heal::gap::{EdgeEdgeGap, VertexEdgeGap};
use crate::intersect::curve_class::p1::{CurveClassification, IntervalPosition};
use crate::intersect::curve_class::p6::MergeIntervalBrep;
use crate::intersect::curve_class::p7::CoincidentMaybe;
use crate::intersect::curve_class::ClassificationInit;
use crate::intersect::point_class::{
    ClassGeometry, ClassObject, PointClassType, PointClassification,
};
use crate::intersect::topology_solver::p2::TopologySolveOptions;
use crate::kernel::Kernel;
use crate::math::{Point2, Point3, Vec3, BIG_DOUBLE, EFF_ZERO, EFF_ZERO_SQRT, PI};
use crate::nurbs::b_spline_curve::{BSplineCurve, BoundingBoxRequest};
use crate::nurbs::b_spline_curve_n_lib::TrimMode;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::query::brep::{self as qbrep, BoundingBoxOptions};
use crate::query::edge as qedge;
use crate::query::face::p1 as qface1;
use crate::query::face::p2::{curve_on_classify_mut, CurveOnClassifyBrep};
use crate::surface::surface::{Surface, SurfaceKind};
use crate::surface::trim_srf_cache::TrimSrfCache;
use crate::topology::brep::{cone_tip, p1};
use crate::topology::brep_cache::{self, BrepCache, CacheObject, CacheSource};
use crate::topology::edge::{
    self, AttributeFilter, NotificationStores, NotifyEnv, NotifyState, SetCurveOptions,
};
use crate::topology::edgeuse::p1::{self as eu1, UvTrimCurveArg};
use crate::topology::edgeuse::p2 as eu2;
use crate::topology::edgeuse::p3 as eu3;
use crate::topology::face::p1 as face1;
use crate::topology::face::p2 as face2;
use crate::topology::face::p3 as face3;
use crate::topology::shell::{self, ShellMembers, ShellType};
use crate::topology::topology::Topology;
use crate::topology::topology_traverser::Marks;
use crate::topology::vertexuse as vu1;
use crate::topology::{
    vertex, Brep, BrepEdit, BrepId, Edge, EdgeId, Edgeuse, EdgeuseId, EdgeuseOwner, FaceId,
    ObjectHandle, RegionId, Shell, ShellId, Vertex, VertexId, Vertexuse, VertexuseId,
    VertexuseOwner,
};

const OP: &str = "topology::brep::p2";

const fn null_deref(reason: &'static str) -> SolidError {
    SolidError::invalid_input(OP, reason)
}

// ---- list queries -------------------------------------------------------------------------

/// `GetEdgeuses`: the edge uses of every B-rep edge (in edge list order, each edge's
/// radial list from its head), filtered by `attribute` (`pOptAttributeId`).
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id.
pub fn edgeuses(b: &Brep, attribute: Option<&AttributeFilter<'_>>) -> Result<Vec<EdgeuseId>> {
    // init output
    let mut out = Vec::new();

    // for every Brep->Edge
    for e in brep_edges(b)? {
        // accumulate all edge->Edgeuses
        out.extend(edge::edgeuses(b, e, attribute, None)?);
    }
    Ok(out)
}

/// `GetShellVertices`: the B-rep vertices (filtered by `attribute`) that are shell
/// vertices, in vertex list order.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id.
pub fn shell_vertices(b: &Brep, attribute: Option<&AttributeFilter<'_>>) -> Result<Vec<VertexId>> {
    let mut out = Vec::new();

    // for every vertex
    for v in brep_vertices(b, attribute)? {
        // collect the Shell vertices
        if vertex::is_shell_vertex(b, v)? {
            out.push(v);
        }
    }
    Ok(out)
}

// ---- model type predicates ----------------------------------------------------------------

/// `IsManifoldSolid`: at least two regions, no shell vertices and only manifold edges.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id.
pub fn is_manifold_solid(b: &Brep) -> Result<bool> {
    is_closed_where(b, edge::is_manifold)
}

/// (Not upstream) Whether `b` is closed and manifold: no shell vertices and only manifold
/// edges, [`is_manifold_solid`] without its clause that the regions number at least two.
/// A body of one closed shell whose finite region is not set, or of several lumps, is
/// closed and manifold whatever its regions say; the offset and shell gates ask this of
/// what they build, so a regions labelling the executive leaves undone is not a refusal.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id.
pub fn is_closed_manifold(b: &Brep) -> Result<bool> {
    closed_where(b, edge::is_manifold)
}

/// [`is_manifold_solid`]'s walk with its edge test given: at least two regions, no shell
/// vertices and `edge_ok` for every edge (not upstream: shared with the closed-body tests
/// that allow other edges, `query::api_queries::brep_is_closed_touching_solids`).
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id; those of `edge_ok`.
pub fn is_closed_where(b: &Brep, edge_ok: impl Fn(&Brep, EdgeId) -> Result<bool>) -> Result<bool> {
    if brep_regions(b)?.len() < 2 {
        return Ok(false);
    }
    closed_where(b, edge_ok)
}

/// No shell vertices and `edge_ok` for every edge: the part of [`is_closed_where`] that
/// does not look at the regions.
fn closed_where(b: &Brep, edge_ok: impl Fn(&Brep, EdgeId) -> Result<bool>) -> Result<bool> {
    if !shell_vertices(b, None)?.is_empty() {
        return Ok(false);
    }

    for e in brep_edges(b)? {
        if !edge_ok(b, e)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// `IsSheet`: one shell, at least one edge, and every edge lamina or manifold.
///
/// # Errors
///
/// Those of `SmBrep::GetShells` ([`p1::shells`], the mark lock);
/// [`SolidError::NotFound`] for a dangling id.
pub fn is_sheet(k: &mut Kernel, b: &Brep) -> Result<bool> {
    // sheets have just one shell
    if brep_shells(k, b)?.len() != 1 {
        return Ok(false);
    }
    sheet_edges(b)
}

/// (Not upstream) [`is_sheet`] for a body of one or more separate sheets: only the infinite
/// region (no solid one, whose shells would count too), at least one shell, at least one edge,
/// and every edge lamina or manifold. A surface made from several profiles at once (a surface
/// extrude of four circles) is one body of four sheets, each a shell of the infinite region.
///
/// # Errors
///
/// Those of `SmBrep::GetShells` ([`p1::shells`], the mark lock);
/// [`SolidError::NotFound`] for a dangling id.
pub fn is_sheets(k: &mut Kernel, b: &Brep) -> Result<bool> {
    if brep_regions(b)?.len() != 1 || brep_shells(k, b)?.is_empty() {
        return Ok(false);
    }
    sheet_edges(b)
}

/// [`is_sheet`]'s edge clause: at least one edge, and every edge lamina or manifold.
fn sheet_edges(b: &Brep) -> Result<bool> {
    // sheets have edges that are all manifold or lamina
    let edges = brep_edges(b)?;
    if edges.is_empty() {
        return Ok(false);
    }
    for e in edges {
        // all edges are lamina or manifold
        if eu1::edge_is_lamina(b, e)? || edge::is_manifold(b, e)? {
            continue;
        }

        // arrive here when edge is not lamina and not manifold
        return Ok(false);
    }

    // arrive here once all edges have been checked
    Ok(true)
}

/// `IsOrientedSheet`: [`is_sheet`] where, across every manifold edge, the face uses of
/// the primary edge use and its radial share an orientation.
///
/// # Errors
///
/// Those of `SmBrep::GetShells` ([`p1::shells`], the mark lock);
/// [`SolidError::InvalidInput`] where upstream dereferences null (a manifold edge's
/// primary edge use, its radial, or either face use missing);
/// [`SolidError::NotFound`] for a dangling id.
pub fn is_oriented_sheet(k: &mut Kernel, b: &Brep) -> Result<bool> {
    // sheets have just one shell
    if brep_shells(k, b)?.len() != 1 {
        return Ok(false);
    }

    // sheets have edges that are all manifold or lamina
    let edges = brep_edges(b)?;
    if edges.is_empty() {
        return Ok(false);
    }

    // for every edge
    for e in edges {
        // Every edge must be a lamina or manifold edge
        if eu1::edge_is_lamina(b, e)? {
            continue;
        }
        if edge::is_manifold(b, e)? {
            // check the faces to make sure they share a common up/down

            // get radial pair of edgeuses
            let eu1_ = eu1::primary_edgeuse(b, e)?.ok_or(null_deref("edge without edge use"))?;
            let eu2_ = eu1::radial(b, eu1_)?.ok_or(null_deref("edge use without radial"))?;

            // get radial pair of faceuses
            let fu1 = eu1::faceuse(b, eu1_)?.ok_or(null_deref("edge use without face use"))?;
            let fu2 = eu1::faceuse(b, eu2_)?.ok_or(null_deref("edge use without face use"))?;

            // This pair of faceuses will share a common up/down
            //  when both faceuses are either
            //    1. the primary faceuse for their faces, or
            //    2. or are not the primary faceuse for their faces.
            if b.faceuse(fu1)?.orientation == b.faceuse(fu2)?.orientation {
                continue;
            }
        }

        // arrive here when edge is either not lamina and not manifold
        // or is not an oriented manifold edge
        return Ok(false);
    }

    // arrive here once all edges have been checked
    Ok(true)
}

// ---- sizes and tolerances -----------------------------------------------------------------

/// `GetMinEdgeBBoxSize`: the smallest box diagonal over the edges whose
/// [`qedge::calculate_bounding_box`] diagonal squared exceeds `SM_EFF_ZERO`, and that
/// edge. Without edges `(0.001, None)`; when no edge qualifies `(sqrt(1234567), None)`
/// (upstream leaves `rpEdge` unassigned in both cases).
///
/// # Errors
///
/// [`SolidError::Unported`] from the box computation's unported callees (other statuses are ignored, as upstream).
pub fn min_edge_bbox_size(k: &Kernel, b: &Brep) -> Result<(f64, Option<EdgeId>)> {
    let edges = brep_edges(b)?;
    if edges.is_empty() {
        // the no-edge brep returns standard default 0.001
        return Ok((0.001, None));
    }
    let mut size = 1_234_567.0;
    let mut found = None;
    let req = BoundingBoxRequest {
        normal: true,
        pseudo: false,
        polar: false,
    };
    // one box for all edges: a failed call (status ignored) leaves the previous box
    let mut bbox = Extent3d::new();
    for e in edges {
        // this is a slow process depending on tessellation
        match qedge::calculate_bounding_box(k, b, e, req, false) {
            Ok(boxes) => {
                if let Some(n) = boxes.normal {
                    bbox = n;
                }
            }
            Err(err) if err.is_unported_or_cancelled() => return Err(err),
            Err(_) => {}
        }
        let diff = bbox.size();
        let size2 = diff.length_squared();
        if size2 < size && size2 > EFF_ZERO {
            size = size2;
            found = Some(e);
        }
    }
    Ok((size.sqrt(), found))
}

/// `SetTolerance` (`SM_USE_OLDTOL`): sets the B-rep tolerance to `new_zone_tol_3d`
/// (a value `<= 0` becomes `SM_ZONE_TOL_3D` times the B-rep box diagonal, `1` when the
/// diagonal is `>= 1e15` or `<= 0`) and raises every smaller face, edge and vertex
/// tolerance to it (passing `update_only_if_larger`, no cascading). Nothing changes when
/// the value equals the current tolerance. `cascade_to_boundaries` (upstream default
/// `TRUE`) is unused upstream.
///
/// Upstream keeps the box of a failed `CalculateBoundingBox` initialised (its status
/// is ignored), so the diagonal of the inside-out box is used then.
///
/// # Errors
///
/// [`SolidError::Unported`] from the B-rep box; [`SolidError::NotFound`] for a dangling
/// id.
pub fn set_tolerance(
    k: &Kernel,
    b: &mut Brep,
    new_zone_tol_3d: f64,
    update_only_if_larger: bool,
    cascade_to_boundaries: bool,
) -> Result<()> {
    // SM_REF1(bCascadeToBndries): not used here
    let _ = cascade_to_boundaries;
    let mut new_tol = new_zone_tol_3d;

    // when sZoneTol3d <= 0.0 compute tol from Bounding box size
    if new_tol <= 0.0 {
        // (status ignored: a failure leaves the initialised box)
        let bbox = crate::error::ignored(qbrep::calculate_bounding_box(
            k,
            &mut *b,
            BoundingBoxOptions::default(),
        ))?;
        // fork 60a8a51: a box that cannot be computed is no size, as an absurd one is not
        let no_box = bbox.is_none();
        let mut size = bbox.unwrap_or_default().size().length();
        if no_box || size >= 1.0e15 || size <= 0.0 {
            size = 1.0;
        }
        // the SmZoneTol3d assignment takes fabs of a positive value
        new_tol = ZONE_TOL_3D * size;
    }

    // no work - current tol same as input tolerance
    #[allow(clippy::float_cmp)]
    if new_tol == b.tolerance() {
        return Ok(());
    }

    // set Brep Tolerance
    b.set_tolerance(new_tol);

    // for every face
    for f in brep_faces(b)? {
        // increase small tolerances to target tol value
        if b.face(f)?.tolerance < new_tol {
            face_set_tolerance(b, f, new_tol, update_only_if_larger)?;
        }
    }

    // for every edge
    for e in brep_edges(b)? {
        // increase small tolerance to target tol value
        if b.edge(e)?.tolerance < new_tol {
            edge::set_tolerance(b, e, new_tol, update_only_if_larger, false)?;
        }
    }

    // for every vertex
    for v in brep_vertices(b, None)? {
        // increase small tolerances to target tol value
        if b.vertex(v)?.tolerance < new_tol {
            vertex::set_tolerance(b, v, new_tol, update_only_if_larger, false)?;
        }
    }
    Ok(())
}

/// Not upstream (#17295): raises the B-rep's tolerance to cover its widest face, edge or vertex
/// tolerance, and with it every smaller one ([`set_tolerance`]); whether it raised.
///
/// The check refuses an item whose tolerance reaches
/// [`LARGE_SMALL_SIZE_RATIO`](crate::geom::tol::LARGE_SMALL_SIZE_RATIO) times the B-rep's
/// (`SmBrep` Test #5 for a face, #59 for an edge, #82 for a vertex). A stitch across a gap
/// gives its edge a tolerance a little over the gap, and a body at the context's zone tolerance
/// (1e-5 by default, a limit of 0.01) reaches the limit at a gap in the hundredths; so do
/// the wide edges the input already had. Where the widest tolerance is at or past the limit the
/// body's goes to a thousandth of it with 1 % room, as a weld bead's does; a body whose items
/// are all under the limit is left as it is.
///
/// # Errors
///
/// Those of [`set_tolerance`]; [`SolidError::NotFound`] for a dangling id.
pub fn cover_widest_tolerance(k: &Kernel, b: &mut Brep) -> Result<bool> {
    let widest = widest_tolerance(b)?;
    let ratio = crate::geom::tol::LARGE_SMALL_SIZE_RATIO;
    if !widest.is_finite() || widest < ratio * b.tolerance() {
        return Ok(false);
    }
    set_tolerance(k, b, widest * 1.01 / ratio, true, true)?;
    Ok(true)
}

/// Not upstream: the widest tolerance of `b`'s faces, edges and vertices; 0 for a body with none.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id.
pub fn widest_tolerance(b: &Brep) -> Result<f64> {
    let mut widest = 0.0_f64;
    for f in brep_faces(b)? {
        widest = widest.max(b.face(f)?.tolerance);
    }
    for e in brep_edges(b)? {
        widest = widest.max(b.edge(e)?.tolerance);
    }
    for v in brep_vertices(b, None)? {
        widest = widest.max(b.vertex(v)?.tolerance);
    }
    Ok(widest)
}

// ---- UV trim curves -----------------------------------------------------------------------

/// `RebuildUVTrimCurves`: rebuilds the UV trim curve of every edge use that has one
/// ([`eu2::rebuild_uv_trim_curve`]); every one is attempted and the last failure is
/// returned.
///
/// # Errors
///
/// The last failing rebuild's error; [`SolidError::Unported`] (immediately) from an
/// unported callee of a rebuild.
pub fn rebuild_uv_trim_curves(k: &Kernel, b: &mut Brep) -> Result<()> {
    // init return
    let mut ret = Ok(());

    // for every Edgeuse
    for eu in edgeuses(b, None)? {
        // skip those without UVTrimCurves (`GetUVTrimCurve()` reads the mate's slot when
        // the edge use holds none, so both members of a mated pair are rebuilt)
        if eu1::uv_trim_curve(b, eu)?.0.is_none() {
            continue;
        }

        // rebuild UVTrimCurve
        match eu2::rebuild_uv_trim_curve(k, b, eu) {
            Ok(()) => {}
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(e) => ret = Err(e),
        }
    }

    // all done
    ret
}

/// (Not upstream) Gives every edge use on a face that holds no UV trim curve the kernel's
/// own, the step a body takes before it is written out as data.
///
/// The walk is [`edgeuses`]`(b, None)`, listed once before any trim is made: the edges in
/// B-rep edge list order, each edge's uses in its radial list order from its head. An edge
/// use is skipped when it has no face use ([`eu1::faceuse`]: a wire edge use) or when its
/// own slot already holds a curve ([`eu1::uv_trim_curve_pointer`]; the mate's slot is not
/// looked at). Every other one gets
/// [`get_or_create_uv_trim_curve`](eu3::get_or_create_uv_trim_curve)`(k, b, eu, false,
/// false, true)`: no distance and no deviation wanted, a UV-space curve allowed. Where the
/// mate holds a curve that call builds nothing (the pair shares the mate's curve) and
/// returns the status of the edge use's own drop record; otherwise it builds a curve and
/// attaches it as that routine does, with whatever tolerance the attaching raises.
///
/// The walk stops at the first failure and nothing is undone: the edge uses before the
/// failing one keep the curves (and tolerances) they were given, the failing one is as its
/// call left it, and the ones after it are not visited. Afterwards, on success, every edge
/// use on a face has a UV trim curve ([`eu1::uv_trim_curve`]: its own or its mate's), and a
/// second call changes nothing.
///
/// # Errors
///
/// The first failure of the walk: an error of a read or of
/// [`get_or_create_uv_trim_curve`](eu3::get_or_create_uv_trim_curve), or the failing
/// status it returned ([`eu3::UvTrimCurveFetch::status`]).
pub fn create_missing_uv_trim_curves(k: &Kernel, b: &mut Brep) -> Result<()> {
    for eu in edgeuses(b, None)? {
        if eu1::faceuse(b, eu)?.is_none() || eu1::uv_trim_curve_pointer(b, eu)?.is_some() {
            continue;
        }
        eu3::get_or_create_uv_trim_curve(k, b, eu, false, false, true)?.status?;
    }
    Ok(())
}

/// (Not upstream, tangency-labs/solidcraft#42935) Fits again every UV trim curve that has slipped
/// along its edge by more than a body written out as data allows
/// (`refit_slipped_trim` of `topology::edgeuse::p3`), after [`create_missing_uv_trim_curves`]. Every
/// other trim stays as it is, to the bit, and so does a slipped one that cannot be replaced: this
/// step refuses no body. Whether any trim was replaced.
///
/// Nothing is done while a file is read ([`Kernel::with_sampled_trim_raise`]): its trims are made
/// as it is read and checked against its own edges, and the work it may do is limited.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id met by the walk; a stop the caller asked for
/// ([`SolidError::is_cancelled`]).
pub fn refit_slipped_uv_trim_curves(k: &Kernel, b: &mut Brep) -> Result<bool> {
    if !k.caches.prove_lazy_trim_raise {
        return Ok(false);
    }
    let mut any = false;
    for eu in edgeuses(b, None)? {
        match eu3::refit_slipped_trim(k, b, eu) {
            Err(e) if e.is_cancelled() => return Err(e),
            Ok(refitted) => any |= refitted,
            // the trim stays: what it was refused for is found where it is checked
            Err(_) => {}
        }
    }
    Ok(any)
}

/// `sm_CheckAndFixUVTrimCurves` (file static, called by `SmBrep::ReadFromFile`):
/// checks every edge use's UV trim curve with `sm_CheckUVTrimCurve` and, as `siRemove`
/// is defined, deletes it when the check fails. Always succeeds upstream.
///
/// # Errors
///
/// Errors of `sm_CheckUVTrimCurve` other than its `SM_ERR` (null dereferences) and of
/// [`eu1::set_uv_trim_curve`].
pub fn check_and_fix_uv_trim_curves(k: &Kernel, b: &mut Brep) -> Result<()> {
    for eu in edgeuses(b, None)? {
        if !check_uv_trim_curve(k, b, eu)? {
            // siRemove: TRUE = delete existing UVTrimCurve
            let _ = eu1::set_uv_trim_curve(b, eu, UvTrimCurveArg::Null, 0.0, true, None)?;
        }
    }
    // not upstream: the check compares only a trim's ends with its edge's, so a kept trim
    // could stray from its edge inside by more than the edge tolerance
    cover_kept_uv_trim_curves(k, b, true)
}

/// Not upstream: after [`check_and_fix_uv_trim_curves`]'s end check, every edge whose kept
/// UV trim curves run off it by more than its tolerance has its tolerance raised to the
/// proved distance. `sm_CheckUVTrimCurve` compares only a trim's two ends with the edge's
/// ends and vertices, so a trim whose image on the face leaves the edge between its ends was
/// kept with a tolerance that does not cover it (`Solids/fillet_ts.smb` edge 29: 2.1e-2 off
/// under 1.9e-5).
///
/// The distance is geometric: how far the face's image `S(W(s))` of the trim, over the
/// trim's own interval, runs from the edge's curve `C` over the edge interval
/// ([`trim_distance_bound`], plus the net's own bound for a surface kept as a definition's
/// net). A trim and its edge need not share a parameterisation (upstream reads a trim over
/// its own interval, normalised), so a trim that lies on its edge with another
/// parameterisation is within tolerance however far `C(t)` and `S(W(t))` are apart at equal
/// `t` (`fillet_ts.smb` edge 27: 3.1e-2 apart at equal `t`, 4.5e-14 off its edge).
///
/// A trim whose distance cannot be enclosed tightly (a curve or surface with no NURB form,
/// a trim that cannot be evaluated, a bound that does not close within the budget) is left
/// as the end check left it: a raise is made only to a bound closed on the distance itself.
/// No trim and no other geometry changes; a tolerance is only raised.
///
/// Each raise, and each vertex tolerance it cascades to, is recorded with the value before
/// it ([`Brep::trim_cover_raises`]): the fit tolerance along a raised edge
/// (`topology::edgeuse::p3::fit_tolerance`) stays the one the read had made, so covering a
/// stray trim does not loosen the geometry fitted later (`Fillet/corner_box.smb` edge 13:
/// its fillet is the one made without the raise).
///
/// A part file's read (`part_file::read_part_from_db`) runs no end check; each B-rep it
/// builds is covered the same way. `end_checked` says whether the end check ran
/// ([`crate::topology::TrimCoverRaises::end_checked`]).
///
/// Every distance is enclosed before any tolerance is raised, so a raise does not change
/// what another use is measured against.
///
/// # Errors
///
/// Those of [`trim_distance_bound`] (a cancelled kernel among them) and of
/// [`edge::set_tolerance`].
///
/// [`trim_distance_bound`]: crate::query::curve_surface_gap::polynomial_pieces::trim_distance_bound
pub(crate) fn cover_kept_uv_trim_curves(k: &Kernel, b: &mut Brep, end_checked: bool) -> Result<()> {
    let mut raises = Vec::new();
    for eu in edgeuses(b, None)? {
        k.check_cancelled(COVER_OP)?;
        if let KeptTrimGap::Bounded(e, gap) = kept_trim_gap(k, b, eu)? {
            raises.push((e, gap));
        }
    }
    let mut record = crate::topology::TrimCoverRaises {
        end_checked,
        ..Default::default()
    };
    // (every vertex tolerance as the read made it, to record those a raise cascades to)
    let vertices: Vec<_> = b.vertices().iter().map(|(v, r)| (v, r.tolerance)).collect();
    for (e, gap) in raises {
        let before = edge::tolerance(b, e)?;
        if gap > before {
            edge::set_tolerance(b, e, gap, true, true)?;
            let after = edge::tolerance(b, e)?;
            record.edges.entry(e).or_insert((before, after)).1 = after;
        }
    }
    for (v, before) in vertices {
        let after = b.vertex(v)?.tolerance;
        if after.to_bits() != before.to_bits() {
            record.vertices.insert(v, (before, after));
        }
    }
    b.set_trim_cover_raises(record);
    Ok(())
}

/// The operation [`cover_kept_uv_trim_curves`] polls cancellation as.
const COVER_OP: &str = "topology::brep::cover_kept_uv_trim_curves";

/// What [`kept_trim_gap`] finds for an edge use.
enum KeptTrimGap {
    /// The edge use holds no trim of its own.
    NoTrim,
    /// The proved bound on the distance of the trim's image from its edge's curve.
    Bounded(EdgeId, f64),
    /// The distance is not enclosed.
    Unbounded,
}

/// The proved distance of edge use `eu`'s own UV trim curve's image from its edge's curve
/// ([`cover_kept_uv_trim_curves`]).
fn kept_trim_gap(k: &Kernel, b: &Brep, eu: EdgeuseId) -> Result<KeptTrimGap> {
    use crate::query::curve_surface_gap::polynomial_pieces::trim_distance_bound;
    use edge as ed;

    let Some(trim) = eu1::uv_trim_curve_pointer(b, eu)? else {
        return Ok(KeptTrimGap::NoTrim);
    };
    let (Some(e), Some(f)) = (eu1::edge(b, eu)?, eu1::face(b, eu)?) else {
        return Ok(KeptTrimGap::Unbounded);
    };
    let (Some(curve), Some(surface)) = (ed::curve(b, e)?, face2::surface(b, f)?) else {
        return Ok(KeptTrimGap::Unbounded);
    };
    let (Some(c), Some(w)) = (nurb_form(curve)?, nurb_form(trim)?) else {
        return Ok(KeptTrimGap::Unbounded);
    };
    // the net's own distance from a definition it is kept for (0 for a plain net)
    let net_bound = surface.procedural_definition().map_or(0.0, |d| d.bound());
    if !(net_bound >= 0.0 && net_bound.is_finite()) {
        return Ok(KeptTrimGap::Unbounded);
    }
    let tol = ed::tolerance(b, e)?;
    let ivl = ed::interval(b, e)?;
    let floor = tol / 100.0;
    // a distance this small is all the cover needs to know: with the net's bound and the
    // sum's rounding below, it is within the tolerance
    let accept = tol / (1.0 + 8.0 * f64::EPSILON) - net_bound;
    let edge_range = [ivl.min(), ivl.max()];
    let own = trim.natural_interval();
    let trim_range = [own.min(), own.max()];
    let gap = trim_distance_bound(k, &c, edge_range, &w, trim_range, surface, floor, accept)?;
    let Some(gap) = gap else {
        return Ok(KeptTrimGap::Unbounded);
    };
    // the sum's rounding, covered
    let bound = (gap + net_bound) * (1.0 + 4.0 * f64::EPSILON);
    if !bound.is_finite() {
        return Ok(KeptTrimGap::Unbounded);
    }
    Ok(KeptTrimGap::Bounded(e, bound))
}

/// The B-spline form of `c` that [`trim_distance_bound`] encloses: a line's B-spline part
/// made with its NURB, the B-spline part of any other curve that is one (`None` for the
/// rest).
///
/// [`trim_distance_bound`]: crate::query::curve_surface_gap::polynomial_pieces::trim_distance_bound
fn nurb_form(c: &Curve) -> Result<Option<std::borrow::Cow<'_, BSplineCurve>>> {
    Ok(match c.kind() {
        CurveKind::Line(l) => Some(l.base_with_nurb()?),
        _ => c.b_spline_base().map(std::borrow::Cow::Borrowed),
    })
}

/// `SwapUV`: claims an unlocked mark and swaps the UV parameterisation of every face
/// (`sm_SwapFaceUV`, which skips faces already marked). Each face's and surface's
/// edit notifications go through `env` ([`p1::swap_face_uv`]).
///
/// # Errors
///
/// [`SolidError::Unported`] from `sm_SwapFaceUV` (`SmFace::SwapUV`,
/// `topology.face_p1`).
pub fn swap_uv(
    k: &mut Kernel,
    b: &mut Brep,
    marks: &mut Marks,
    env: &mut NotifyEnv<'_>,
) -> Result<()> {
    let faces = brep_faces(b)?;

    // increment and lock an unlocked mark
    let mut lock = MarkLock::new(std::slice::from_mut(&mut k.context), 0, ALL_MARKS)?;
    let mark = lock.mark_type();

    // for every face
    let mut res = Ok(());
    for f in faces {
        // swap the face's orientation - watch for composites (sm_SwapFaceUV is void:
        // only an unported callee stops the loop)
        if let Err(e) = p1::swap_face_uv(k, b, marks, f, mark, env) {
            if e.is_unported_or_cancelled() {
                res = Err(e);
                break;
            }
        }
    }
    lock.release(std::slice::from_mut(&mut k.context))?;
    res
}

// ---- unported callees ---------------------------------------------------------------------

/// `SmBrep::GetEdges`.
fn brep_edges(b: &Brep) -> Result<Vec<EdgeId>> {
    p1::edges(b, None)
}

/// `SmBrep::GetFaces`.
fn brep_faces(b: &Brep) -> Result<Vec<FaceId>> {
    p1::faces(b, None)
}

/// `SmBrep::GetVertices(.., pOptAttributeId)`.
fn brep_vertices(b: &Brep, attribute: Option<&AttributeFilter<'_>>) -> Result<Vec<VertexId>> {
    p1::vertices(b, attribute)
}

/// `SmBrep::GetRegions`.
fn brep_regions(b: &Brep) -> Result<Vec<RegionId>> {
    p1::regions(b, None)
}

/// `SmBrep::GetShells`.
fn brep_shells(k: &mut Kernel, b: &Brep) -> Result<Vec<ShellId>> {
    p1::shells(k, b, None)
}

/// `sm_CheckUVTrimCurve`: `true` for `SM_SUCCESS`, `false` for its `SM_ERR`.
fn check_uv_trim_curve(k: &Kernel, b: &Brep, eu: EdgeuseId) -> Result<bool> {
    match p1::check_uv_trim_curve(k, b, eu) {
        Ok(()) => Ok(true),
        Err(e) if e.upstream_status() == Some(SM_ERR) => Ok(false),
        Err(e) => Err(e),
    }
}

/// `SmFace::SetTolerance(tol, bUpdateOnlyIfLarger, FALSE)` ([`face3::set_tolerance`]).
fn face_set_tolerance(
    b: &mut Brep,
    f: FaceId,
    tol: f64,
    update_only_if_larger: bool,
) -> Result<()> {
    face3::set_tolerance(b, f, tol, update_only_if_larger, false)
}

// ---- notifications ------------------------------------------------------------------------

/// An object a B-rep notification names (`SmObject*`): a topology entity of this
/// B-rep, or any other object by identity (geometry, another B-rep, ...).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotifyArg {
    /// A face, edge, vertex or other topology record of this B-rep.
    Entity(EntityRef),
    /// Any other object.
    Object(ObjectRef),
}

/// What [`ArenaNotifyState::seed`] has visited, for the tests of the callers that must not
/// seed a whole B-rep for each edit they make (solidcraft#15786). Compiled only for tests.
/// Counted on the thread that seeds: `cargo test` runs a crate's tests side by side in one
/// process, and a process-wide counter would mix in the seedings of every other test that
/// touched a B-rep while the measuring test ran (#29786).
#[cfg(test)]
pub(crate) mod seeded {
    use std::cell::Cell;

    thread_local! {
        static CALLS: Cell<u64> = const { Cell::new(0) };
        static ENTITIES: Cell<u64> = const { Cell::new(0) };
    }

    pub(crate) fn note(entities: usize) {
        CALLS.with(|c| c.set(c.get() + 1));
        ENTITIES.with(|c| c.set(c.get() + entities as u64));
    }

    /// The calls and the entities this thread visited since the last [`take`].
    pub(crate) fn take() -> (u64, u64) {
        (
            CALLS.with(|c| c.replace(0)),
            ENTITIES.with(|c| c.replace(0)),
        )
    }
}

/// How often [`restore_decoded_attributes`] has gone through a B-rep's attributes, for the
/// tests of the callers that must not do it for each edit they make. Counted as [`seeded`] is.
#[cfg(test)]
pub(crate) mod restored {
    use std::cell::Cell;

    thread_local! {
        static CALLS: Cell<u64> = const { Cell::new(0) };
    }

    pub(super) fn note() {
        CALLS.with(|c| c.set(c.get() + 1));
    }

    /// The calls on this thread since the last [`take`].
    pub(crate) fn take() -> u64 {
        CALLS.with(|c| c.replace(0))
    }
}

impl NotifyArg {
    fn object_ref(self, env: &NotifyEnv<'_>) -> ObjectRef {
        match self {
            Self::Entity(e) => (env.key_of)(e),
            Self::Object(r) => r,
        }
    }
}

/// The spatial cache of a B-rep (`SmCacheMgr::GetObjectCache(SM_OC_BREP, pBrep)`)
/// that [`notify`] keeps up to date, with the kernel its boxes are computed in.
pub struct BrepCacheSlot<'a> {
    /// The kernel.
    pub kernel: &'a Kernel,
    /// The cache; `None` when the B-rep has none.
    pub cache: &'a mut Option<BrepCache>,
}

/// The B-rep's identity (`this` of `SmBrep::Notify`).
#[must_use]
pub const fn brep_ref(b: &Brep) -> ObjectRef {
    ObjectRef {
        type_code: BREP_TYPE,
        key: b.key(),
    }
}

/// `Notify`: keeps the B-rep's spatial cache (`SmCacheMgr::GetObjectCache(SM_OC_BREP,
/// this)`, `cache`) in step with the change, then passes the notification to
/// `SmSAGObject::Notify` with the B-rep as `this`:
///
/// | operation                  | cache effect                                      |
/// |----------------------------|---------------------------------------------------|
/// | `PreEdit`, `Destruction`   | the cache is deleted                              |
/// | `MergeInBrep`              | `data2` leaves its tree                           |
/// | `RmFromBrep`               | `data1` leaves its tree                           |
/// | `SplitInBrep`              | `data2`, `data3` (each unless it is `data1`) join their trees |
/// | `AddToBrep`                | `data1` joins its tree                            |
///
/// Only edges, vertices and faces are in a tree; other objects are skipped.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] where upstream dereferences null (a cache without the
/// tree, a face without surface); [`SolidError::Unported`] from unported callees
/// (rebuilding a cache, `query.brep`); errors of `SmSAGObject::Notify`.
pub fn notify(
    b: &Brep,
    env: &mut NotifyEnv<'_>,
    cache: Option<&mut BrepCacheSlot<'_>>,
    operation: NotifyOperation,
    data: [Option<NotifyArg>; 3],
) -> Result<()> {
    notify_with_body_identity(b, env, cache, operation, data, brep_ref(b))
}

/// Notify using the caller's authoritative identity for this actual body.
/// Cache edits and region propagation share [`notify`]'s implementation.
///
/// # Errors
/// The same cache and notification errors as [`notify`].
pub fn notify_with_body_identity(
    b: &Brep,
    env: &mut NotifyEnv<'_>,
    cache: Option<&mut BrepCacheSlot<'_>>,
    operation: NotifyOperation,
    data: [Option<NotifyArg>; 3],
    body: ObjectRef,
) -> Result<()> {
    use NotifyOperation as N;
    let [d1, d2, d3] = data;
    let mut slot = cache;
    match operation {
        N::PreEdit | N::Destruction => {
            if let Some(s) = slot.as_deref_mut() {
                *s.cache = None;
            }
        }
        // deleted pData2 should be removed from appropriate BrepCache obj SpatialTree
        N::MergeInBrep => rm_from_spatial_tree(b, env, &mut slot, d2)?,
        // deleted pData1 should be removed from appropriate BrepCache obj SpatialTree
        N::RmFromBrep => rm_from_spatial_tree(b, env, &mut slot, d1)?,
        // add new topology object pData2 to appropriate BrepCache obj SpatialTree
        N::SplitInBrep => {
            if d1 != d2 {
                add_to_spatial_tree(b, env, &mut slot, d2)?;
            }
            if d1 != d3 {
                add_to_spatial_tree(b, env, &mut slot, d3)?;
            }
        }
        N::AddToBrep => add_to_spatial_tree(b, env, &mut slot, d1)?,
        _ => {}
    }

    // Propagate notification up hierarchy
    let refs = [d1, d2, d3].map(|d| d.map(|a| a.object_ref(env)));
    let [r1, r2, r3] = refs;
    let regions = BrepRegions {
        b,
        key_of: env.key_of,
    };
    a_object::sag_notify_with_regions(
        &mut *env.records,
        &mut *env.attributes,
        env.context.as_deref_mut(),
        operation,
        body,
        r1,
        r2,
        r3,
        Some(&regions),
    )
}

/// The regions of the notifying B-rep, by the identities its notifications carry
/// (`SmRegion::GetBrep` and the region flags of the attribute handlers reached from
/// [`notify`]): a region attribute names a region by [`NotifyEnv::key_of`]. A key that
/// is no region of this B-rep stays unresolved ([`SolidError::Unported`], as without a
/// lookup).
struct BrepRegions<'a> {
    b: &'a Brep,
    key_of: &'a dyn Fn(EntityRef) -> ObjectRef,
}

impl shell::RegionLookup for BrepRegions<'_> {
    fn resolve_region(&self, object: ObjectKey) -> Result<shell::RegionRef<'_>> {
        for (region_id, _) in self.b.regions().iter() {
            if (self.key_of)(EntityRef::Region(region_id)).key == object {
                return Ok(shell::RegionRef {
                    brep: self.b,
                    brep_id: BrepId::from_index(0),
                    region_id,
                });
            }
        }
        // UNPORTED(topology.shell): SmRegion::GetBrep of a region outside the notifying B-rep.
        // Needs a cross-B-rep lookup (design change). Upstream `SmRegion::GetBrep` follows the region's own pointer into any B-rep, but this
        // lookup borrows only the notifying one. The handlers reach regions through
        // this lookup only for the regions of the merge/split being notified, which
        // all belong to the notifying B-rep; the boolean propagation path resolves
        // regions of both operands through the caller-supplied lookup instead
        // (`boolean::merge::p1`). Covered by `brep_regions_lookup_defers_foreign_key`.
        Err(SolidError::unported("SmRegion::GetBrep", "topology.shell"))
    }
}

/// The identity of a region in a [`RegionNotifyState`]: its arena identity
/// (`loopuse::notify_ref`, `SmRegion_TYPE`), the
/// scheme of [`ArenaNotifyState`], so a caller decoding the events' keys (the heal path's
/// topology tracker) reads every state's keys alike. Any other entity maps to a key
/// without record (`(0, u64::MAX)`, which no arena identity is and the decoder rejects),
/// so notifying its `SmTopology` part through that state is [`SolidError::InvalidInput`],
/// never a silent success.
#[must_use]
pub fn region_only_key(e: EntityRef) -> ObjectRef {
    match e {
        EntityRef::Region(_) => crate::topology::loopuse::notify_ref(e),
        _ => ObjectRef {
            type_code: 0,
            key: ObjectKey(u64::MAX),
        },
    }
}

/// The notification state of a caller that holds no attribute state: the heal path
/// (its API carries no `AttributeStore` at any level, so `SmSAGObject` attribute
/// propagation during healing is not modelled) and difftest adapters. It is an empty
/// attribute store plus a default `SmTopology` record for every region of the B-rep,
/// which such a caller never changes, keyed by [`region_only_key`].
#[derive(Debug, Default)]
pub struct RegionNotifyState {
    /// The regions' `SmTopology` records.
    pub records: crate::topology::topology::NotifyRecords,
    /// The attribute store (empty, or the edited B-rep's own attributes).
    pub attributes: AttributeStore,
}

impl RegionNotifyState {
    /// A default record for every region of `b`.
    #[must_use]
    pub fn new(b: &Brep) -> Self {
        let records = b
            .regions()
            .iter()
            .map(|(r, _)| {
                (
                    region_only_key(EntityRef::Region(r)).key,
                    Topology::default(),
                )
            })
            .collect();
        Self {
            records,
            attributes: AttributeStore::default(),
        }
    }

    /// The [`NotifyEnv`] over this state (no context).
    pub fn env(&mut self) -> NotifyEnv<'_> {
        NotifyEnv {
            records: &mut self.records,
            attributes: &mut self.attributes,
            context: None,
            key_of: &region_only_key,
        }
    }
}

/// The notification state of an arena-only caller: a plain entry point that keeps no
/// `SmTopology` records or attribute store of its own (the `topology.brep_p5` entry points
/// without a notification environment, the heal path, `CopyEdges`). Upstream every object
/// carries its `SmTopology` part and attributes; such a caller models neither, so the
/// notification runs on a default record for every object of the B-rep, keyed by its
/// arena identity (`loopuse::notify_ref`), and an attribute store that is empty, or
/// holds the B-rep's own attributes for the edit (`Self::with_attributes_of`). The records are never read back: they exist so that
/// `SmTopology::Notify`'s flag propagation finds both objects, as upstream it always does.
/// The identities are unique within one B-rep only.
#[derive(Debug, Default)]
pub struct ArenaNotifyState {
    /// Each object's default `SmTopology` record.
    pub records: crate::topology::topology::NotifyRecords,
    /// The (empty) attribute store.
    pub attributes: AttributeStore,
}

impl ArenaNotifyState {
    /// A default record for every object of `b` (and the B-rep itself).
    #[must_use]
    pub fn new(b: &Brep) -> Self {
        let mut state = Self::default();
        state.seed(b);
        state
    }

    /// Adds a default record for every object of `b` that has none yet (a second B-rep
    /// of the same edit, or objects the edit created).
    pub fn seed(&mut self, b: &Brep) {
        use crate::topology::loopuse::notify_ref;
        let mut all = vec![EntityRef::Brep(BrepId::from_index(0))];
        all.extend(b.regions().iter().map(|(x, _)| EntityRef::Region(x)));
        all.extend(b.shells().iter().map(|(x, _)| EntityRef::Shell(x)));
        all.extend(b.faceuses().iter().map(|(x, _)| EntityRef::Faceuse(x)));
        all.extend(b.faces().iter().map(|(x, _)| EntityRef::Face(x)));
        all.extend(b.loopuses().iter().map(|(x, _)| EntityRef::Loopuse(x)));
        all.extend(b.loops().iter().map(|(x, _)| EntityRef::Loop(x)));
        all.extend(b.edgeuses().iter().map(|(x, _)| EntityRef::Edgeuse(x)));
        all.extend(b.edges().iter().map(|(x, _)| EntityRef::Edge(x)));
        all.extend(b.vertexuses().iter().map(|(x, _)| EntityRef::Vertexuse(x)));
        all.extend(b.vertices().iter().map(|(x, _)| EntityRef::Vertex(x)));
        #[cfg(test)]
        seeded::note(all.len());
        if self.records.is_empty() {
            // Bulk build (sorted input is O(n)); the same map as entry-by-entry.
            self.records = all
                .into_iter()
                .map(|e| (notify_ref(e).key, Topology::default()))
                .collect();
            return;
        }
        for e in all {
            self.records.or_default(notify_ref(e).key);
        }
    }

    /// [`Self::with_attributes_of`] reusing the records of an earlier state
    /// ([`Self::into_records`]): they end exactly as [`Self::new`] makes them, a default
    /// record for every object of `b` and the B-rep and no other
    /// ([`Self::reusing`]). For a caller that makes many edits of a large B-rep in a row
    /// (the stitch's glues), where a fresh map per edit is quadratic.
    pub(crate) fn with_attributes_of_reusing(
        records: crate::topology::topology::NotifyRecords,
        b: &mut Brep,
        serial: Option<u64>,
    ) -> Self {
        let mut state = Self::reusing(records, b, serial);
        state.attributes = b.take_attributes();
        state
    }

    /// [`Self::new`] reusing the records of an earlier state ([`Self::into_records`]):
    /// they end exactly as [`Self::new`] makes them, but only what changed since they
    /// were last made so for `b` is visited
    /// ([`reseed_records`](crate::topology::brep::p3::reseed_records)). `serial` is `b`'s
    /// serial in the context the edit notifies through, if it has one.
    pub(crate) fn reusing(
        records: crate::topology::topology::NotifyRecords,
        b: &mut Brep,
        serial: Option<u64>,
    ) -> Self {
        let mut state = Self {
            records,
            attributes: AttributeStore::default(),
        };
        state.ready_for_next_edit(b, serial);
        state
    }

    /// Makes the records those [`Self::new`] makes for `b` as it now is, visiting only what
    /// changed ([`Self::reusing`]), and leaves the attributes held: for a run of edits of `b`
    /// under one state, which gives `b` its attributes back once
    /// ([`Self::restore_attributes`] looks at every attributed object).
    pub(crate) fn ready_for_next_edit(&mut self, b: &mut Brep, serial: Option<u64>) {
        use crate::topology::loopuse::{entity_of_notify_key, notify_ref};
        let scheme = crate::topology::brep::p3::KeyScheme {
            key_of: &notify_ref,
            entity_of: &entity_of_notify_key,
            brep_key: notify_ref(EntityRef::Brep(BrepId::from_index(0))).key,
            serial,
        };
        crate::topology::brep::p3::reseed_records(&mut self.records, b, &scheme);
    }

    /// The records, for [`Self::with_attributes_of_reusing`].
    pub(crate) fn into_records(self) -> crate::topology::topology::NotifyRecords {
        self.records
    }

    /// [`Self::new`] holding `b`'s own attributes ([`Brep::add_attribute`], keyed by the
    /// same arena identities), so the edit's notifications propagate them with SMLib's
    /// handlers, as upstream's live on the objects the edit changes. `b` holds none
    /// until [`Self::restore_attributes`] gives them back. Only for an edit of `b`
    /// alone: a second B-rep [`Self::seed`]ed in shares its identities.
    pub(crate) fn with_attributes_of(b: &mut Brep) -> Self {
        let mut state = Self::new(b);
        state.attributes = b.take_attributes();
        state
    }

    /// Gives `b` the attributes this state's notifications left on its live objects
    /// (pair of [`Self::with_attributes_of`]); the lists of objects the edit deleted
    /// are cleared, as upstream's destructors do.
    ///
    /// # Errors
    /// None in practice.
    pub(crate) fn restore_attributes(&mut self, b: &mut Brep) -> Result<()> {
        restore_decoded_attributes(
            b,
            core::mem::take(&mut self.attributes),
            &crate::topology::loopuse::entity_of_notify_key,
        )
    }

    /// The [`NotifyEnv`] over this state, notifying through `context` (the kernel's,
    /// when the caller holds it mutably: its notify callbacks see the events, as upstream
    /// the B-rep's context's do).
    pub fn env<'a>(
        &'a mut self,
        context: Option<&'a mut crate::geom::context::Context>,
    ) -> NotifyEnv<'a> {
        NotifyEnv {
            records: &mut self.records,
            attributes: &mut self.attributes,
            context,
            key_of: &crate::topology::loopuse::notify_ref,
        }
    }
}

/// The tag of a copy's source identities ([`copy_source_ref`]): above the arena kinds
/// (`kind << 32`, kinds up to 10) and below the kernel's keys.
const COPY_SOURCE_TAG: u64 = 1 << 48;

/// The identity of `e` as the source object of a copy between two B-reps
/// ([`CopyNotifyState`]): its [`notify_ref`](crate::topology::loopuse::notify_ref) key
/// tagged, so that it differs from every destination object's key.
#[must_use]
pub fn copy_source_ref(e: EntityRef) -> ObjectRef {
    let r = crate::topology::loopuse::notify_ref(e);
    ObjectRef {
        type_code: r.type_code,
        key: ObjectKey(r.key.0 | COPY_SOURCE_TAG),
    }
}

/// The entity a [`copy_source_ref`] key names, if any.
fn entity_of_copy_source_key(key: ObjectKey) -> Option<EntityRef> {
    if key.0 & COPY_SOURCE_TAG == 0 {
        return None;
    }
    crate::topology::loopuse::entity_of_notify_key(ObjectKey(key.0 & !COPY_SOURCE_TAG))
}

/// The notification state of a copy from one B-rep into another (`CopyFaces`), holding
/// both B-reps' own attributes ([`Brep::add_attribute`]) so that the copy's
/// notifications propagate them with SMLib's handlers (`SmAObject::Notify`: each
/// attribute's `Copy` behaviour onto the new object), as upstream's live on the objects.
/// Destination objects are keyed by
/// [`notify_ref`](crate::topology::loopuse::notify_ref) (the [`NotifyEnv::key_of`] of
/// [`Self::env`]), source objects by [`copy_source_ref`]. Each B-rep holds no attributes
/// until [`Self::restore_attributes`] gives them back. (not upstream: an attribute that
/// both B-reps' objects list afterwards, a reference behaviour's, is one object upstream;
/// here each B-rep gets its own.)
#[derive(Debug, Default)]
pub struct CopyNotifyState {
    /// Each object's default `SmTopology` record.
    pub records: crate::topology::topology::NotifyRecords,
    /// Both B-reps' attributes.
    pub attributes: AttributeStore,
}

impl CopyNotifyState {
    /// A default record for every object of `src` (source identities) and `dest`, and
    /// both B-reps' attributes. Pass an empty `dest` for a copy constructor.
    ///
    /// # Errors
    /// Those of `seed_brep_attributes` (a B-rep store that names no object).
    pub fn with_attributes_of(src: &mut Brep, dest: &mut Brep) -> Result<Self> {
        let mut state = Self::default();
        // (the destination's records, and under the destination identities those of
        // `src`'s arena ids as well, as `ArenaNotifyState::new(dest)` + `seed(src)`: the
        // copy's new objects are notified before anything else names them)
        let mut dest_state = ArenaNotifyState::new(dest);
        dest_state.seed(src);
        state.records = dest_state.records;
        for e in brep_entities(src) {
            state.records.or_default(copy_source_ref(e).key);
        }
        seed_brep_attributes(
            &mut state.attributes,
            dest.take_attributes(),
            &crate::topology::loopuse::notify_ref,
        )?;
        seed_brep_attributes(
            &mut state.attributes,
            src.take_attributes(),
            &copy_source_ref,
        )?;
        Ok(state)
    }

    /// The [`NotifyEnv`] over this state, keyed by the destination identities and
    /// notifying through `context` (as [`ArenaNotifyState::env`]).
    pub fn env<'a>(
        &'a mut self,
        context: Option<&'a mut crate::geom::context::Context>,
    ) -> NotifyEnv<'a> {
        NotifyEnv {
            records: &mut self.records,
            attributes: &mut self.attributes,
            context,
            key_of: &crate::topology::loopuse::notify_ref,
        }
    }

    /// Gives each B-rep the attributes this state's notifications left on its live
    /// objects (pair of [`Self::with_attributes_of`]); the lists of deleted objects are
    /// cleared, as upstream's destructors do.
    ///
    /// # Errors
    /// None in practice.
    pub fn restore_attributes(&mut self, src: &mut Brep, dest: &mut Brep) -> Result<()> {
        let store = core::mem::take(&mut self.attributes);
        let mut for_src = store.clone();
        let mut for_dest = store;
        give_attributes(src, &mut for_src, &entity_of_copy_source_key)?;
        give_attributes(
            dest,
            &mut for_dest,
            &crate::topology::loopuse::entity_of_notify_key,
        )?;
        src.set_attributes(for_src);
        dest.set_attributes(for_dest);
        Ok(())
    }
}

/// Every object of `b` that a notification may name (the B-rep and its arena objects).
fn brep_entities(b: &Brep) -> Vec<EntityRef> {
    let mut all = vec![EntityRef::Brep(BrepId::from_index(0))];
    all.extend(b.regions().iter().map(|(x, _)| EntityRef::Region(x)));
    all.extend(b.shells().iter().map(|(x, _)| EntityRef::Shell(x)));
    all.extend(b.faceuses().iter().map(|(x, _)| EntityRef::Faceuse(x)));
    all.extend(b.faces().iter().map(|(x, _)| EntityRef::Face(x)));
    all.extend(b.loopuses().iter().map(|(x, _)| EntityRef::Loopuse(x)));
    all.extend(b.loops().iter().map(|(x, _)| EntityRef::Loop(x)));
    all.extend(b.edgeuses().iter().map(|(x, _)| EntityRef::Edgeuse(x)));
    all.extend(b.edges().iter().map(|(x, _)| EntityRef::Edge(x)));
    all.extend(b.vertexuses().iter().map(|(x, _)| EntityRef::Vertexuse(x)));
    all.extend(b.vertices().iter().map(|(x, _)| EntityRef::Vertex(x)));
    all
}

/// Keeps in `store` the lists of `b`'s live objects that `decode` names (renamed to their
/// [`notify_ref`](crate::topology::loopuse::notify_ref) keys), clears the others, and
/// drops the attributes no remaining list names.
fn give_attributes(
    b: &Brep,
    store: &mut AttributeStore,
    decode: &dyn Fn(ObjectKey) -> Option<EntityRef>,
) -> Result<()> {
    if !store.attributed_objects().is_empty() {
        let listed = b.listed_entities();
        store.retain_rekeyed(&|key| {
            decode(key)
                .filter(|&e| b.still_has(&listed, e))
                .map(|e| crate::topology::loopuse::notify_ref(e).key)
        })?;
        store.retain_listed();
    }
    Ok(())
}

/// (not upstream: upstream attributes live on the objects.) Moves `source`, a B-rep's
/// own attribute store (keyed by [`crate::topology::loopuse::notify_ref`]), into an
/// operation's `store` under that operation's identities `key_of` of the same objects.
///
/// # Errors
/// [`SolidError::InvalidInput`] for a list whose key names no object, or for two lists
/// `key_of` gives one key (see [`distinct_listed_keys`]); a store that cannot grow.
pub fn seed_brep_attributes(
    store: &mut AttributeStore,
    source: AttributeStore,
    key_of: &dyn Fn(EntityRef) -> ObjectRef,
) -> Result<()> {
    let named: Vec<ObjectKey> = source
        .attributed_objects()
        .into_iter()
        .filter_map(crate::topology::loopuse::entity_of_notify_key)
        .map(|e| key_of(e).key)
        .collect();
    if has_repeated_key(named) {
        return Err(shared_attribute_key(
            "topology::brep::p2::seed_brep_attributes",
        ));
    }
    store.absorb(source, &|key| {
        crate::topology::loopuse::entity_of_notify_key(key)
            .map(|e| key_of(e).key)
            .ok_or(SolidError::invalid_input(
                "topology::brep::p2::seed_brep_attributes",
                "attribute list names no object",
            ))
    })
}

/// (not upstream) Ends an operation's naming of `b`: `b`'s own attributes become the
/// lists `store` holds for its live objects, named by `decode` (an operation identity
/// to the entity it names); every other list is cleared, as upstream's object
/// destructor does ([`AttributeStore::retain_rekeyed`]).
///
/// # Errors
/// None in practice.
pub(crate) fn restore_decoded_attributes(
    b: &mut Brep,
    mut store: AttributeStore,
    decode: &dyn Fn(ObjectKey) -> Option<EntityRef>,
) -> Result<()> {
    if !store.attributed_objects().is_empty() {
        #[cfg(test)]
        restored::note();
        let live = &*b;
        let listed = ListedFlags::of(live);
        store.retain_rekeyed(&|key| {
            decode(key)
                .filter(|&e| listed.still_has(live, e))
                .map(|e| crate::topology::loopuse::notify_ref(e).key)
        })?;
    }
    b.set_attributes(store);
    Ok(())
}

/// Whether two of `keys` are equal: in one pass when they increase (a naming that keeps
/// the order of the notification keys, as an edit's does), else once sorted.
fn has_repeated_key(mut keys: Vec<ObjectKey>) -> bool {
    let increasing = |keys: &[ObjectKey]| keys.iter().zip(keys.iter().skip(1)).all(|(a, b)| a < b);
    if increasing(&keys) {
        return false;
    }
    keys.sort_unstable();
    keys.iter().zip(keys.iter().skip(1)).any(|(a, b)| a == b)
}

/// The faces, edges and vertices on a B-rep's lists ([`Brep::listed_entities`]) as
/// flags by arena index, so that an edit's end asks [`Brep::still_has`] of each
/// attributed object without sorting the whole B-rep into a set.
struct ListedFlags {
    faces: Vec<bool>,
    edges: Vec<bool>,
    vertices: Vec<bool>,
}

impl ListedFlags {
    fn of(b: &Brep) -> Self {
        // (a listed index past the arena's slots names no live object, so leaving it out
        // changes no answer of `still_has`)
        fn flags(slots: usize, listed: impl Iterator<Item = u32>) -> Vec<bool> {
            let mut on = vec![false; slots];
            for i in listed {
                if let Some(flag) = usize::try_from(i).ok().and_then(|i| on.get_mut(i)) {
                    *flag = true;
                }
            }
            on
        }
        Self {
            faces: flags(
                b.faces().slot_count(),
                b.face_list().iter().map(|f| f.index()),
            ),
            edges: flags(
                b.edges().slot_count(),
                b.edge_list().iter().map(|e| e.index()),
            ),
            vertices: flags(
                b.vertices().slot_count(),
                b.vertex_list().iter().map(|v| v.index()),
            ),
        }
    }

    /// [`Brep::still_has`] of `e` in `b`, these flags being its listed objects.
    fn still_has(&self, b: &Brep, e: EntityRef) -> bool {
        let on = |flags: &[bool], i: u32| {
            usize::try_from(i)
                .ok()
                .and_then(|i| flags.get(i))
                .is_some_and(|&flag| flag)
        };
        b.is_live_entity(e)
            && match e {
                EntityRef::Face(f) => on(&self.faces, f.index()),
                EntityRef::Edge(x) => on(&self.edges, x.index()),
                EntityRef::Vertex(v) => on(&self.vertices, v.index()),
                _ => true,
            }
    }
}

/// [`restore_decoded_attributes`] for identities `key_of` without a decoder: `b`'s
/// live objects are named by `key_of` and given the lists `store` holds for them;
/// `store` itself is left as it is.
///
/// # Errors
/// [`SolidError::InvalidInput`] when `key_of` gives two live objects the key of a list
/// in `store` ([`distinct_listed_keys`]); `b` is then left as it is.
pub fn restore_keyed_attributes(
    b: &mut Brep,
    store: &AttributeStore,
    key_of: &dyn Fn(EntityRef) -> ObjectRef,
) -> Result<()> {
    if store.attributed_objects().is_empty() {
        b.set_attributes(AttributeStore::default());
        return Ok(());
    }
    let names = distinct_listed_keys(
        b,
        key_of,
        &|key| !store.attributes(key).is_empty(),
        "topology::brep::p2::restore_keyed_attributes",
    )?;
    restore_decoded_attributes(b, store.clone(), &|key| names.get(&key).copied())
}

/// The refusal of a naming that gives two objects one attribute key.
const fn shared_attribute_key(operation: &'static str) -> SolidError {
    SolidError::invalid_input(operation, "the naming gives two objects one attribute key")
}

/// (not upstream: upstream's attributes live on the objects.) `b`'s live objects by
/// their key under `key_of` (the last one named for a key no list holds), refusing a
/// naming that gives two of them the key of an attribute list (`listed`): stores key
/// by [`ObjectKey`] alone, so such a list would silently pass to one of them and the
/// other would lose its own. Arena identities ([`brep_cache::arena_identity`], and so
/// [`Brep::owner_identity`] under any scheme but [`crate::topology::NamingScheme::Notify`])
/// are such a naming: a face, an edge and a vertex of one index share their key;
/// [`crate::topology::loopuse::notify_ref`] is not.
///
/// # Errors
/// [`SolidError::InvalidInput`] for such a key.
pub(crate) fn distinct_listed_keys(
    b: &Brep,
    key_of: &dyn Fn(EntityRef) -> ObjectRef,
    listed: &dyn Fn(ObjectKey) -> bool,
    operation: &'static str,
) -> Result<BTreeMap<ObjectKey, EntityRef>> {
    let mut names = BTreeMap::new();
    for e in live_entities(b) {
        let key = key_of(e).key;
        if names.insert(key, e).is_some() && listed(key) {
            return Err(shared_attribute_key(operation));
        }
    }
    Ok(names)
}

/// Every live object of `b` that can carry attributes (all but the B-rep itself).
pub(crate) fn live_entities(b: &Brep) -> Vec<EntityRef> {
    let mut all = Vec::new();
    all.extend(b.regions().iter().map(|(x, _)| EntityRef::Region(x)));
    all.extend(b.shells().iter().map(|(x, _)| EntityRef::Shell(x)));
    all.extend(b.faceuses().iter().map(|(x, _)| EntityRef::Faceuse(x)));
    all.extend(b.faces().iter().map(|(x, _)| EntityRef::Face(x)));
    all.extend(b.loopuses().iter().map(|(x, _)| EntityRef::Loopuse(x)));
    all.extend(b.loops().iter().map(|(x, _)| EntityRef::Loop(x)));
    all.extend(b.edgeuses().iter().map(|(x, _)| EntityRef::Edgeuse(x)));
    all.extend(b.edges().iter().map(|(x, _)| EntityRef::Edge(x)));
    all.extend(b.vertexuses().iter().map(|(x, _)| EntityRef::Vertexuse(x)));
    all.extend(b.vertices().iter().map(|(x, _)| EntityRef::Vertex(x)));
    all
}

/// The identities a rebuilt cache keys its edge/face owners by.
fn cache_keys(env: &NotifyEnv<'_>, object: CacheObject) -> ObjectRef {
    caller_cache_key(env.key_of, object)
}

/// The identity of a cache object under the caller's topology naming `key_of` (the
/// names its edges, faces and vertices own their geometry under); other objects keep
/// their [`brep_cache::arena_identity`].
pub fn caller_cache_key(key_of: &dyn Fn(EntityRef) -> ObjectRef, object: CacheObject) -> ObjectRef {
    match object {
        CacheObject::Edge(e) | CacheObject::Curve(e) => key_of(EntityRef::Edge(e)),
        CacheObject::Face(f) | CacheObject::Surface(f) => key_of(EntityRef::Face(f)),
        CacheObject::Vertex(v) => key_of(EntityRef::Vertex(v)),
        other => brep_cache::arena_identity(other),
    }
}

/// The spatial tree an added object goes to.
#[derive(Clone, Copy)]
enum TreeKind {
    Vertex,
    Curve,
    Surface,
}

/// `pTree->AddToSpatialTree(box, object)`; on failure the cache is deleted and
/// rebuilt (`SmCacheMgr::GetOrCreateObjectCache`, which leaves no cache when the
/// build fails softly).
fn add_to_tree(
    b: &Brep,
    env: &NotifyEnv<'_>,
    slot: &mut Option<&mut BrepCacheSlot<'_>>,
    kind: TreeKind,
    bbox: &Extent3d,
    object: Option<CacheObject>,
) -> Result<()> {
    let Some(s) = slot.as_deref_mut() else {
        return Ok(());
    };
    let Some(cache) = s.cache.as_mut() else {
        return Ok(());
    };
    let tree = match kind {
        TreeKind::Vertex => cache.vertex_tree_mut(),
        TreeKind::Curve => cache.curve_tree_mut(),
        TreeKind::Surface => cache.surface_tree_mut(),
    }
    .ok_or(null_deref("B-rep cache without spatial tree"))?;
    // (not upstream, #26758) a face that joins the surface tree with a surface its box may not
    // hold (`face_box_holds_surface`): the tree no longer vouches for its surface boxes, so
    // the segment cull keeps them all
    if let (TreeKind::Surface, Some(CacheObject::Surface(f))) = (kind, object) {
        let exact = b
            .face(f)
            .ok()
            .and_then(|data| data.surface.as_ref())
            .is_some_and(crate::intersect::topology_solver::p2::face_box_holds_surface);
        if !exact {
            tree.set_surface_boxes_exact(false);
        }
    }
    match tree.add_to_spatial_tree(bbox, object, NodeGeomType::Default) {
        Ok(()) => return Ok(()),
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Err(_) => {}
    }
    let kernel = s.kernel;
    *s.cache = None;
    let rebuilt = {
        let keys = |o: CacheObject| cache_keys(env, o);
        brep_cache::make_brep_cache(kernel, CacheSource::Brep(b), &keys)
    };
    let cache = match rebuilt {
        Ok(c) => Some(c),
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Err(_) => None,
    };
    if let Some(s) = slot.as_deref_mut() {
        *s.cache = cache;
    }
    Ok(())
}

/// `pTree->RmFromSpatialTree(box, object)`; a miss only asserts upstream.
fn rm_from_tree(
    slot: &mut Option<&mut BrepCacheSlot<'_>>,
    kind: TreeKind,
    bbox: &Extent3d,
    object: CacheObject,
) -> Result<()> {
    let Some(s) = slot.as_deref_mut() else {
        return Ok(());
    };
    let Some(cache) = s.cache.as_mut() else {
        return Ok(());
    };
    let tree = match kind {
        TreeKind::Vertex => cache.vertex_tree_mut(),
        TreeKind::Curve => cache.curve_tree_mut(),
        TreeKind::Surface => cache.surface_tree_mut(),
    }
    .ok_or(null_deref("B-rep cache without spatial tree"))?;
    // SM_ASSERT_MSG when not found
    let _found = tree.rm_from_spatial_tree(bbox, Some(object))?;
    Ok(())
}

/// The kernel of the B-rep's cache slot, when it has a cache.
fn cache_kernel<'k>(slot: &Option<&mut BrepCacheSlot<'k>>) -> Option<&'k Kernel> {
    slot.as_ref()
        .and_then(|s| s.cache.is_some().then_some(s.kernel))
}

/// `sm_AddToSpatialTree`: adds a new edge's curve (box of the edge, grown by its
/// tolerance), vertex (its point grown by its tolerance) or face's surface (box of the
/// face, grown by its tolerance) to the B-rep cache's tree; nothing without cache.
fn add_to_spatial_tree(
    b: &Brep,
    env: &NotifyEnv<'_>,
    slot: &mut Option<&mut BrepCacheSlot<'_>>,
    new: Option<NotifyArg>,
) -> Result<()> {
    let Some(NotifyArg::Entity(entity)) = new else {
        return Ok(());
    };
    // when brep has a cache
    let Some(k) = cache_kernel(slot) else {
        return Ok(());
    };
    match entity {
        // add new edge->Curve to BrepCache->CurveTree
        EntityRef::Edge(e) => {
            let data = b.edge(e)?;
            // Get edge bounding box (status ignored: the box stays initialised)
            let mut bbox = edge_box(k, b, e)?;
            bbox.expand_absolute(data.tolerance);
            let curve = data.curve.as_ref().map(|_| CacheObject::Curve(e));
            add_to_tree(b, env, slot, TreeKind::Curve, &bbox, curve)
        }
        // add new vertex->Point to BrepCache->VertexTree
        EntityRef::Vertex(v) => {
            let data = b.vertex(v)?;
            let mut bbox = Extent3d::from_point(data.point);
            bbox.expand_absolute(data.tolerance);
            add_to_tree(
                b,
                env,
                slot,
                TreeKind::Vertex,
                &bbox,
                Some(CacheObject::Vertex(v)),
            )
        }
        // add new face->surface to BrepCache->SurfaceTree
        EntityRef::Face(f) => {
            let data = b.face(f)?;
            let mut bbox = face_box(k, b, f)?;
            bbox.expand_absolute(data.tolerance);
            let surface = data.surface.as_ref().map(|_| CacheObject::Surface(f));
            add_to_tree(b, env, slot, TreeKind::Surface, &bbox, surface)
        }
        _ => Ok(()),
    }
}

/// `sm_RmFromSpatialTree`: removes an edge's curve (box of the curve over the edge
/// interval, its natural interval for a wire; only when the edge owns the curve), a
/// vertex (box of its point) or a face's surface (box of the face; only when the face
/// owns the surface) from the B-rep cache's tree; nothing without cache.
fn rm_from_spatial_tree(
    b: &Brep,
    env: &NotifyEnv<'_>,
    slot: &mut Option<&mut BrepCacheSlot<'_>>,
    old: Option<NotifyArg>,
) -> Result<()> {
    let Some(NotifyArg::Entity(entity)) = old else {
        return Ok(());
    };
    // when brep has a cache
    let Some(k) = cache_kernel(slot) else {
        return Ok(());
    };
    match entity {
        EntityRef::Edge(e) => {
            let data = b.edge(e)?;
            let this = (env.key_of)(EntityRef::Edge(e));
            // skip edges that are part of a composite edge
            let Some(curve) = data.curve.as_ref() else {
                return Ok(());
            };
            if curve.owner() != Some(this) {
                return Ok(());
            }
            // the full curve box for wires (the curve may be shared)
            let domain = if edge::is_wire(b, e)? {
                curve.natural_interval()
            } else {
                data.interval
            };
            // get obj bounding box (status ignored: the box stays initialised)
            let req = BoundingBoxRequest {
                normal: true,
                pseudo: false,
                polar: false,
            };
            let bbox = match curve.calculate_bounding_box(k, &domain, req, true) {
                Ok(boxes) => boxes.normal.unwrap_or_else(Extent3d::new),
                Err(err) if err.is_unported_or_cancelled() => return Err(err),
                Err(_) => Extent3d::new(),
            };
            rm_from_tree(slot, TreeKind::Curve, &bbox, CacheObject::Curve(e))
        }
        EntityRef::Vertex(v) => {
            let bbox = Extent3d::from_point(b.vertex(v)?.point);
            rm_from_tree(slot, TreeKind::Vertex, &bbox, CacheObject::Vertex(v))
        }
        EntityRef::Face(f) => {
            let data = b.face(f)?;
            let this = (env.key_of)(EntityRef::Face(f));
            let surface = data
                .surface
                .as_ref()
                .ok_or(null_deref("face without surface"))?;
            // when face is not a part of a composite face
            if surface.owner() != Some(this) {
                return Ok(());
            }
            let bbox = face_box(k, b, f)?;
            rm_from_tree(slot, TreeKind::Surface, &bbox, CacheObject::Surface(f))
        }
        _ => Ok(()),
    }
}

/// `SmEdge::CalculateBoundingBox(&box)` with its status ignored (the box stays
/// initialised on failure).
fn edge_box(k: &Kernel, b: &Brep, e: EdgeId) -> Result<Extent3d> {
    let req = BoundingBoxRequest {
        normal: true,
        pseudo: false,
        polar: false,
    };
    match qedge::calculate_bounding_box(k, b, e, req, false) {
        Ok(boxes) => Ok(boxes.normal.unwrap_or_else(Extent3d::new)),
        Err(err) if err.is_unported_or_cancelled() => Err(err),
        Err(_) => Ok(Extent3d::new()),
    }
}

/// `SmFace::CalculateBoundingBox(box)` (default `bTight = FALSE`) with its status ignored
/// (`SE`; the box stays initialised on failure), as [`edge_box`].
fn face_box(k: &Kernel, b: &Brep, f: FaceId) -> Result<Extent3d> {
    match qface1::calculate_bounding_box(k, b, f, false) {
        Ok(bbox) => Ok(bbox),
        Err(err) if err.is_unported_or_cancelled() => Err(err),
        Err(_) => Ok(Extent3d::new()),
    }
}

// ---- caches -------------------------------------------------------------------------------

/// `DeleteStaleCaches`: deletes the trimmed-surface cache (`SM_OC_TRIMSRF`, here the
/// caller-held `caches` keyed by face) of every face with a surface whose cache is
/// marked `m_bFaceWasModified`.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id.
pub fn delete_stale_caches<O: Copy + PartialEq>(
    b: &Brep,
    caches: &mut BTreeMap<FaceId, TrimSrfCache<O>>,
) -> Result<()> {
    // For every Face - delete stale Surface caches
    for f in brep_faces(b)? {
        // skip faces without surfaces or without caches
        if b.face(f)?.surface.is_none() {
            continue;
        }
        let Some(cache) = caches.get(&f) else {
            continue;
        };

        // if the cache is marked as modified - delete the cache
        if cache.base().face_was_modified {
            caches.remove(&f);
        }
    }
    Ok(())
}

// ---- solutions ----------------------------------------------------------------------------

/// `sm_GetPointFromSol` (file static, used by `SmBrep::ProjectAndTrim`): the 3D point of
/// object `index` of a topology-solver solution: a vertex's point, an edge's (or edge
/// curve's) curve at its parameter, or a face's surface at its two parameters. Earlier
/// objects skip one parameter per curve or edge and two per face (by kind, also for
/// objects the B-rep does not hold). An object of any other kind gives the origin
/// (upstream signals `SM_ERR` and returns `(0,0,0)`).
///
/// # Errors
///
/// [`SolidError::InvalidInput`] where upstream reads a null object, an edge without
/// curve, a face without surface or a parameter past the solution's, and for a curve,
/// edge or face object the B-rep does not hold (the port cannot evaluate it); the evaluation's
/// error (upstream ignores it and returns an uninitialised point).
pub fn point_from_solution(
    k: &Kernel,
    b: &Brep,
    solution: &Solution<CacheObject>,
    index: usize,
) -> Result<Point3> {
    let param = |i: usize| -> Result<f64> {
        solution
            .start
            .parameters
            .get(i)
            .copied()
            .ok_or(null_deref("solution parameter out of range"))
    };
    let mut start = 0usize;
    for ii in 0..=index {
        // Get the object from the solution.
        let object = solution
            .objects
            .get(ii)
            .copied()
            .flatten()
            .ok_or(null_deref("null solution object"))?;
        if ii == index {
            match object {
                CacheObject::Vertex(v) => return Ok(b.vertex(v)?.point),
                CacheObject::Edge(e) | CacheObject::Curve(e) => {
                    let curve = b
                        .edge(e)?
                        .curve
                        .as_ref()
                        .ok_or(null_deref("edge without curve"))?;
                    // Evaluate the curve at the current parameter
                    return curve.evaluate_point(k, param(start)?);
                }
                CacheObject::Face(f) => {
                    let surface = b
                        .face(f)?
                        .surface
                        .as_ref()
                        .ok_or(null_deref("face without surface"))?;
                    // Initialize a 2D point using two parameters from the solution
                    let uv = Point2::new(param(start)?, param(start + 1)?);
                    return surface.evaluate_point(k, uv);
                }
                // a curve, edge or face the B-rep does not hold: upstream evaluates it
                CacheObject::Other(r)
                    if is_curve_class(r.type_code)
                        || edge::TYPE == r.type_code
                        || face2::TYPE == r.type_code =>
                {
                    return Err(null_deref("solution object outside the B-rep"));
                }
                _ => {}
            }
        } else {
            // This is not the index we want, move down to the next start
            // parameter based on the type of the object.
            match object {
                CacheObject::Curve(_) | CacheObject::Edge(_) => start += 1,
                CacheObject::Face(_) => start += 2,
                CacheObject::Other(r) => {
                    if is_curve_class(r.type_code) || edge::TYPE == r.type_code {
                        start += 1;
                    }
                    if face2::TYPE == r.type_code {
                        start += 2;
                    }
                }
                _ => {}
            }
        }
    }
    // SE(SM_ERR)
    Ok(Point3::new(0.0, 0.0, 0.0))
}

// ---- classification -----------------------------------------------------------------------

/// The region of an edge use's shell (`pEU->GetShell()->GetRegion()`).
fn edgeuse_region(b: &Brep, eu: EdgeuseId) -> Result<Option<RegionId>> {
    let s = eu1::shell(b, eu)?.ok_or(null_deref("edge use without shell"))?;
    shell_region(b, s)
}

/// `LocalCurveSector`: the region containing the curve interval between the curve's
/// start ([`OrientType::Same`]) or end ([`OrientType::Opposite`]) and its known
/// intersection `hit` with the B-rep, found by stepping `10 * GetTolerance()` along
/// the curve and sectoring the face, the edge's radial sectors, or the faces and edges
/// around the vertex hit (each voting for a region). `None` when the vote
/// finds no region.
///
/// # Errors
///
/// `SM_ERR` for a hit that is not a face, edge or vertex, for an edge whose sectoring
/// finds no edge use, and for a vertex use that is neither an edge nor a loop vertex
/// use; (not upstream) [`QueryFailure::VertexSectorsDisagree`] for a vertex hit whose
/// votes name more than one region, or at a cone's tip one of whose edges reads the curve on the
/// wrong side of the cone (`cone_tip`); errors of the curve evaluations and sectoring; [`SolidError::InvalidInput`]
/// where upstream dereferences null; [`SolidError::Unported`] from
/// the sectoring callees.
///
/// A face hit is sectored from its (u, v) and only reads `b`; an edge's radial sectoring and
/// a vertex's write through [`BrepEdit::edit`] (so under
/// [`Brep::with_rollback_on_write`] they take the snapshot first).
pub fn local_curve_sector<'e>(
    k: &Kernel,
    b: impl Into<BrepEdit<'e>>,
    curve: &Curve,
    interval: &Extent1d,
    orientation: OrientType,
    hit: &PointClassification<EntityRef>,
) -> Result<Option<RegionId>> {
    let mut b = b.into();
    // Do this thing by stepping off the curve end a little and finding
    // the closest face point.  Compute the normals of the found face
    // and see which one is toward the point.

    // evaluate Curve EndPoint tangent at intersection
    let mut test_dir = if orientation == OrientType::Same {
        let pv = curve.evaluate(k, interval.min(), 1, true, true)?;
        *pv.get(1).ok_or(null_deref("missing tangent"))?
    } else {
        let pv = curve.evaluate(k, interval.max(), 1, false, true)?;
        -*pv.get(1).ok_or(null_deref("missing tangent"))?
    };

    // evaluate Curve NearEndPoint - this is for classifying vertex corners where this
    // point is dropped to all vertex->faces
    let d3_step = b.tolerance() * 10.0;
    let (length, _) = curve.approximate_length(k, interval, 10, false)?;
    let t_step = d3_step / length * (interval.max() - interval.min());
    let t_test = if orientation == OrientType::Same {
        interval.min() + t_step
    } else {
        interval.max() - t_step
    };
    let test_pnt = curve.evaluate_point(k, t_test)?;
    test_dir *= t_step / test_dir.length();

    // switch on the intersection type
    match (hit.point_class(), hit.object()) {
        (PointClassType::Face, Some(EntityRef::Face(f))) => {
            // Just find the local sectoring of this one face.
            let uv_guess = hit.uv_param();
            let (_dist, region) =
                p1::find_sector_of_face(k, b.reborrow(), f, Some(uv_guess), test_pnt, test_dir)?;
            Ok(region)
        }
        (PointClassType::Edge, Some(EntityRef::Edge(e))) => {
            // when intersecting a wire - the region is just the wire's region
            if edge::is_wire(&b, e)? {
                let eu = eu1::primary_edgeuse(&b, e)?.ok_or(null_deref("edge without edge use"))?;
                return edgeuse_region(&b, eu);
            }

            // classify the curve against the radial sectors of the intersected edge
            let sector = edge::find_radial_sector_of_curve(
                k,
                b.edit()?,
                e,
                hit.t_param(),
                curve,
                interval,
                orientation,
                true,
            )?;
            let found = sector
                .radial_edgeuse
                .ok_or_else(|| SolidError::topology(OP, TopologyFailure::NoRadialSector))?;

            // region of point is region of classification sector
            edgeuse_region(&b, found)
        }
        (PointClassType::Vertex, Some(EntityRef::Vertex(v))) => {
            // when intersecting a shellVertex - the region is just the vertex's region
            if vertex::is_shell_vertex(&b, v)? {
                let vu =
                    vertex::primary_vertexuse(&b, v)?.ok_or(null_deref("vertex without use"))?;
                let s = vu1::shell(&b, vu)?.ok_or(null_deref("vertex use without shell"))?;
                return shell_region(&b, s);
            }

            // Find the local sectoring of all of the faces around
            // this vertex and use the one which is closest to the point.
            let mut regions: Vec<Option<RegionId>> = Vec::new();
            let mut votes: Vec<u64> = Vec::new();

            // Not upstream (#37969): the faces that come to a tip here, whose edges can read the
            // curve on the wrong side of it (`cone_tip`)
            let tips = tips_at(k, &b, v)?;
            let back = test_dir.length_and_unit().map(|(_, d)| d);
            // one whole cone tells its side itself, and a tip that is not round none
            if let (&[(f, tip)], 1) = (tips.as_slice(), vertex::faces(&b, v)?.len()) {
                let Some(outside) = back.and_then(|d| tip.outside(d)) else {
                    return Err(SolidError::query(OP, QueryFailure::VertexSectorsDisagree));
                };
                let side = tip.outward() * if outside { 1.0 } else { -1.0 };
                let (_dist, region) =
                    p1::find_sector_of_face(k, b.reborrow(), f, Some(tip.beside), test_pnt, side)?;
                return Ok(region);
            }

            // for every vertexuse
            for vu in vertex::vertexuses(&b, v)? {
                if vu1::is_edge_vertexuse(&b, vu)? {
                    // vertex connects to an edge
                    let Some(eu) = vu1::edgeuse(&b, vu)? else {
                        continue;
                    };

                    // get region by classifying Curve against vertex->Edge
                    let e = b
                        .edgeuse(eu)?
                        .edge
                        .ok_or(null_deref("edge use without edge"))?;
                    let ivl = b.edge(e)?.interval;
                    let at_start = b.edgeuse(eu)?.orientation == OrientType::Same;
                    let mut edge_t = if at_start { ivl.min() } else { ivl.max() };
                    if !tips.is_empty() {
                        let ruling = edge_leaves_along(k, &b, e, at_start)?;
                        // a face has no normal at its tip: the edge's sectors are read beside it
                        edge_t = ivl.evaluate(if at_start { 1e-3 } else { 1.0 - 1e-3 });
                        if let (Some(ruling), Some(back)) = (ruling, back) {
                            // (the other edges there may not know of the cone either, as the
                            // one between two flat cuts through its axis: no vote is left out)
                            if tips.iter().any(|(_, tip)| tip.misread_by(ruling, back)) {
                                return Err(SolidError::query(
                                    OP,
                                    QueryFailure::VertexSectorsDisagree,
                                ));
                            }
                        }
                    }
                    let sector = edge::find_radial_sector_of_curve(
                        k,
                        b.edit()?,
                        e,
                        edge_t,
                        curve,
                        interval,
                        orientation,
                        true,
                    )?;
                    let Some(found) = sector.radial_edgeuse else {
                        continue;
                    };
                    let region = edgeuse_region(&b, found)?;
                    p1::vote_for_region(&mut regions, &mut votes, region);
                } else {
                    // when vertex DOES NOT connect to an edge
                    if vu1::is_loop_vertexuse(&b, vu)? {
                        // TestPnt can be classified against vertexuse->Face
                        let fu = vu1::faceuse(&b, vu)?
                            .ok_or(null_deref("vertex use without face use"))?;
                        let f = b
                            .faceuse(fu)?
                            .face
                            .ok_or(null_deref("face use without face"))?;
                        let (_dist, found) =
                            p1::find_sector_of_face(k, b.reborrow(), f, None, test_pnt, test_dir)?;
                        p1::vote_for_region(&mut regions, &mut votes, found);
                    } else {
                        return Err(SolidError::topology(
                            OP,
                            TopologyFailure::Defect {
                                why: "a use of a vertex that is not a shell vertex belongs to \
                                      neither an edge nor a loop, though the kernel gives every \
                                      use of such a vertex to one of them",
                            },
                        ));
                    }
                }
            }

            // Not upstream (#36299): each edge's vote reads the curve against that edge's two
            // faces alone, which bound the space round the vertex only near the edge. A curve
            // leaving the vertex away from an edge (across the end of a seam between tangent
            // faces, under the face that ends it) can lie on the far side of that edge's faces
            // and still in the material, and the edge then votes for the wrong region. Votes
            // naming more than one region say no region for certain, and the caller fires its
            // next ray, as for a ray grazing an edge.
            if regions.len() > 1 {
                return Err(SolidError::query(OP, QueryFailure::VertexSectorsDisagree));
            }
            p1::find_highest_vote(&regions, &votes)
        }
        _ => Err(SolidError::topology(OP, TopologyFailure::HitNotOnBoundary)),
    }
}

/// The faces of `b` whose surface comes to a tip at `v`, each with it ([`cone_tip`]). A face
/// whose surface does not evaluate has none.
///
/// # Errors
///
/// Those of the topology reads; port errors of the evaluation.
fn tips_at(k: &Kernel, b: &Brep, v: VertexId) -> Result<Vec<(FaceId, cone_tip::Tip)>> {
    let point = vertex::point(b, v)?;
    let tolerance = vertex::tolerance(b, v)?.max(b.tolerance());
    let mut tips = Vec::new();
    for f in vertex::faces(b, v)? {
        let Some(surface) = face2::surface(b, f)? else {
            continue;
        };
        if matches!(surface.kind(), SurfaceKind::Plane(_)) {
            continue;
        }
        let domain = face2::uv_domain(b, f)?;
        let tip = cone_tip::tip_of_face(k, surface, &domain, point, tolerance);
        if let Some(tip) = native_failure(tip)?.flatten() {
            tips.push((f, tip));
        }
    }
    Ok(tips)
}

/// The unit direction edge `e` leaves one of its ends along, its start or else its end; `None`
/// where its curve gives none.
///
/// # Errors
///
/// Those of the topology reads; port errors of the evaluation.
fn edge_leaves_along(k: &Kernel, b: &Brep, e: EdgeId, start: bool) -> Result<Option<Vec3>> {
    let record = b.edge(e)?;
    let Some(curve) = record.curve.as_ref() else {
        return Ok(None);
    };
    let (t, sign) = if start {
        (record.interval.min(), 1.0)
    } else {
        (record.interval.max(), -1.0)
    };
    let along = native_failure(curve.evaluate(k, t, 1, start, true))?;
    Ok(along
        .and_then(|d| d.get(1).copied())
        .and_then(|d| (d * sign).length_and_unit())
        .map(|(_, unit)| unit))
}

/// Where a point on faces' common boundary lies: an edge of the faces or a vertex of it.
struct SharedBoundary {
    class: PointClassType,
    object: EntityRef,
    /// The edge's curve parameter of the point (of the edge the point is on, or ends in).
    parameter: f64,
}

/// The edge, or the vertex at an end of it, that `point` lies on and that `face` shares with
/// one of `others`: the edge of `face` that borders another of those faces and is nearest
/// `point`, when `point` is within `tolerance` of its curve. `None` when `face` shares no
/// edge with them or the point is not on one.
///
/// A ray aimed at an edge can meet both faces ending there, each in a point of its boundary,
/// and report no hit on the edge itself: the faces are then at one distance. Which side of
/// either face alone the ray start is on says nothing about the region it is in (it can be
/// the far side of the one and the near side of the other), but the radial sectors of the edge
/// do.
///
/// `others` is empty when the ray found the one face alone. It can still be at an edge: the solves
/// keep a hit only within the ray's tolerance (1e-12 in a boolean) of the nearest one, and a fitted
/// edge lies off its faces by more, so the other face's hit was dropped and the edge's own missed.
/// Then every edge `face` shares with another face counts, but not at its ends: there `face`'s own
/// answer stands, as a vertex is read by a vote of its edges, each as if it ran on for ever, and
/// near the tip of a pyramid of six sides four of six vote for the wrong side.
///
/// # Errors
///
/// Those of the topology reads and the point drops.
fn shared_boundary_of_faces(
    k: &Kernel,
    b: &Brep,
    face: FaceId,
    others: &[FaceId],
    point: Point3,
) -> Result<Option<SharedBoundary>> {
    // The point is on an edge only within the edge's own tolerance (the body's linear tolerance
    // at least), not within the distance by which two face hits count as tied.
    let mut nearest: Option<(f64, EdgeId, f64)> = None;
    for e in crate::topology::topology_traverser::face_edges(b, face)? {
        let faces = edge::faces(b, e, None)?;
        let shared = |f: &FaceId| {
            if others.is_empty() {
                *f != face
            } else {
                others.contains(f)
            }
        };
        if !faces.iter().any(shared) {
            continue;
        }
        let record = b.edge(e)?;
        let Some(curve) = record.curve.as_ref() else {
            continue;
        };
        let tolerance = record.tolerance.max(b.tolerance());
        // (most lone hits are well inside their face: a box costs less than a point drop)
        if others.is_empty() {
            let request = BoundingBoxRequest {
                normal: true,
                pseudo: false,
                polar: false,
            };
            let boxed = native_failure(qedge::calculate_bounding_box(k, b, e, request, false))?
                .and_then(|boxes| boxes.normal);
            if boxed.is_some_and(|x| !x.contains_point(point, tolerance)) {
                continue;
            }
        }
        let dropped = curve.drop_point(
            k,
            &record.interval,
            point,
            None,
            tolerance,
            None,
            SolverOperation::Minimize,
        )?;
        if dropped.success
            && dropped.distance <= tolerance
            && nearest.is_none_or(|(d, ..)| dropped.distance < d)
        {
            nearest = Some((dropped.distance, e, dropped.parameter));
        }
    }
    let Some((_, e, parameter)) = nearest else {
        return Ok(None);
    };
    // At an end of the edge the point is at its vertex, which the faces around it classify.
    let record = b.edge(e)?;
    let tolerance = record.tolerance.max(b.tolerance());
    let curve = record
        .curve
        .as_ref()
        .ok_or_else(|| null_deref("edge without curve"))?;
    for (end, vertex) in [
        (record.interval.min(), edge::start_vertex(b, e)?),
        (record.interval.max(), edge::end_vertex(b, e)?),
    ] {
        if let Some(vertex) = vertex {
            if curve.evaluate_point(k, end)?.distance(point) <= tolerance {
                if others.is_empty() {
                    return Ok(None);
                }
                return Ok(Some(SharedBoundary {
                    class: PointClassType::Vertex,
                    object: EntityRef::Vertex(vertex),
                    parameter,
                }));
            }
        }
    }
    Ok(Some(SharedBoundary {
        class: PointClassType::Edge,
        object: EntityRef::Edge(e),
        parameter,
    }))
}

/// What [`ray_fire`] found.
#[derive(Debug, Clone, PartialEq)]
pub struct RayFireResult {
    /// `rpRegionOfPoint`: the region containing the ray's start point. (Not upstream)
    /// `None` from [`ray_fire_kept`] at a vertex hit whose votes name more than one region
    /// ([`QueryFailure::VertexSectorsDisagree`]): no region holds the start for certain, and
    /// the hit still stands.
    pub region: Option<RegionId>,
    /// `rRayIntersection`: the best ray/B-rep intersection (unknown when the ray hits
    /// nothing).
    pub intersection: PointClassification<EntityRef>,
}

/// The topology entity a B-rep cache object stands for (also the solution objects of
/// `SmBrep::Point3DClassify`'s boundary solve, unit `query.brep`).
pub(crate) fn cache_entity(object: CacheObject) -> Result<EntityRef> {
    match object {
        CacheObject::Vertex(v) => Ok(EntityRef::Vertex(v)),
        CacheObject::Edge(e) | CacheObject::Curve(e) => Ok(EntityRef::Edge(e)),
        CacheObject::Face(f) | CacheObject::Surface(f) => Ok(EntityRef::Face(f)),
        _ => Err(null_deref("ray hit an object outside the B-rep")),
    }
}

/// `RayFire`: fires a ray from `start` along `direction` through the B-rep (solver
/// operation `SM_SO_RAYFIRE` on the B-rep with its `cache`; `brep_id`, `keys` and
/// `owner_of` as in [`BrepObjects`](crate::topology::brep_cache::BrepObjects)) and classifies
/// the start point: the infinite region (or the first region when there is none) when
/// nothing is hit, else the region [`local_curve_sector`] finds stepping back from the
/// closest, lowest dimensional hit along the ray. A hit on a face within the B-rep's tolerance
/// of its boundary (or whose clamped surface point lies on its boundary) is one on the boundary
/// (not upstream). `answer_limit` bounds the distance
/// searched (`pOptAnswerLimit`).
///
/// # Errors
///
/// `SM_ERR` when the best hit is closer than `SM_EFF_ZERO * (1 + max |start|)`, and (not
/// upstream) [`QueryFailure::TangentAlongEdge`] when it is on a curved edge the ray grazes
/// ([`ray_grazes_edge`]), and (not upstream) [`QueryFailure::RayAlongFace`] when it reaches
/// a non-wire edge in the surface of one of the edge's faces, and (not upstream)
/// [`QueryFailure::VertexSectorsDisagree`] when it is on a vertex whose edges and faces vote
/// for different regions ([`local_curve_sector`]), so the caller fires another ray
/// ([`ray_fire_kept`] returns these three hits with no region instead);
/// errors of the B-rep box, the solve, the classification load and [`local_curve_sector`];
/// [`SolidError::Unported`] from the callees.
#[allow(clippy::too_many_arguments)] // one upstream routine
pub fn ray_fire(
    k: &Kernel,
    b: &mut Brep,
    brep_id: BrepId,
    cache: &BrepCache,
    keys: &dyn Fn(CacheObject) -> ObjectRef,
    owner_of: &dyn Fn(ObjectRef) -> Option<ObjectRef>,
    start: Point3,
    direction: Vec3,
    ray_zone_tol_3d: f64,
    answer_limit: Option<f64>,
) -> Result<RayFireResult> {
    ray_fire_with_solver(
        k,
        b,
        start,
        direction,
        ray_zone_tol_3d,
        answer_limit,
        SplitVertexVote::Refuse,
        |mut b, point, options| {
            let identity = crate::query::brep::BrepIdentity {
                brep_id,
                keys,
                owner_of,
            };
            crate::query::brep::solve_mutable_brep_point(
                k,
                b.edit()?,
                &identity,
                cache,
                point,
                options,
            )
        },
    )
}

/// [`ray_fire`] whose solve finds the face surface caches `faces` holds from earlier solves
/// of `b` in the same state, and keeps those it makes for the next
/// ([`crate::query::brep::solve_mutable_brep_point_kept`]; upstream's
/// `smsurf_GetSurfaceCache` finds a face's cache an earlier ray fire made): the same answer,
/// without each face's trimmed cache made again for each ray. (Not upstream) It answers the
/// ray's hit: a hit that does not tell the start's region (a vertex whose votes name more than
/// one region, an edge the ray grazes or reaches along one of the edge's faces) is returned
/// with no region (`region` `None`) instead of the refusal [`leaves_region_unknown`] names. Its
/// caller, the body's ray fire, reads the hit alone; the point classification and region
/// nesting, which read the region, fire their next ray on the refusal. A ray that runs along a
/// face it starts on is answered with what it meets after its start, not refused for that face
/// ([`TopologyFailure::HitAtRayStart`]); one that leaves the start's faces at an angle is refused.
///
/// # Errors
///
/// As [`ray_fire`], except the refusals [`leaves_region_unknown`] names.
#[allow(clippy::too_many_arguments)] // one upstream routine
pub fn ray_fire_kept<'e>(
    k: &Kernel,
    b: impl Into<BrepEdit<'e>>,
    brep_id: BrepId,
    cache: &BrepCache,
    faces: &crate::query::brep::KeptFaceCaches,
    keys: &dyn Fn(CacheObject) -> ObjectRef,
    owner_of: &dyn Fn(ObjectRef) -> Option<ObjectRef>,
    start: Point3,
    direction: Vec3,
    ray_zone_tol_3d: f64,
    answer_limit: Option<f64>,
) -> Result<RayFireResult> {
    ray_fire_with_solver(
        k,
        b,
        start,
        direction,
        ray_zone_tol_3d,
        answer_limit,
        SplitVertexVote::KeepHit,
        |b, point, options| {
            let identity = crate::query::brep::BrepIdentity {
                brep_id,
                keys,
                owner_of,
            };
            crate::query::brep::solve_mutable_brep_point_kept(
                k, b, &identity, cache, faces, point, options,
            )
        },
    )
}

/// What a ray fire does at a hit that does not tell the region of the ray's start
/// ([`leaves_region_unknown`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SplitVertexVote {
    /// The fire fails, so a caller that reads the region fires its next ray.
    Refuse,
    /// The hit is returned with no region, for a caller that reads the hit alone.
    KeepHit,
}

/// Whether `e` refuses only the region of a ray's start, and not the ray's hit: the hit is
/// found, and the edges and faces round it do not tell which side the ray comes from.
fn leaves_region_unknown(e: &SolidError) -> bool {
    matches!(
        e.query_failure(),
        Some(
            QueryFailure::RayAlongFace
                | QueryFailure::TangentAlongEdge
                | QueryFailure::VertexSectorsDisagree
        )
    )
}

/// Shared numeric ray selection and sector classification; the caller supplies the
/// solve's geometry access, including mutable lazy preparation when available.
fn ray_fire_with_solver<'e>(
    k: &Kernel,
    b: impl Into<BrepEdit<'e>>,
    start: Point3,
    direction: Vec3,
    ray_zone_tol_3d: f64,
    answer_limit: Option<f64>,
    split_vote: SplitVertexVote,
    solve: impl FnMut(
        BrepEdit<'_>,
        Point3,
        TopologySolveOptions<'_>,
    ) -> Result<crate::geom::solution_array::SolutionArray<CacheObject>>,
) -> Result<RayFireResult> {
    let b = b.into();
    // (the loose box, `tight` off: it only reads the B-rep)
    let bbox = qbrep::calculate_bounding_box(k, &*b, BoundingBoxOptions::default())?;
    ray_fire_split_vote(
        k,
        b,
        bbox,
        start,
        direction,
        ray_zone_tol_3d,
        answer_limit,
        split_vote,
        false,
        solve,
    )
}

/// [`ray_fire`] over the B-rep's box `bbox` and the caller's solve, for the callers that read
/// the region (the point classification, region nesting): a vertex hit whose votes name more
/// than one region fails with [`QueryFailure::VertexSectorsDisagree`].
/// Each of them can fire another ray, so a lone face hit at an edge is classed by the edge
/// ([`shared_boundary_of_faces`], not upstream).
pub(crate) fn ray_fire_with_bbox_and_solver<'e>(
    k: &Kernel,
    b: impl Into<BrepEdit<'e>>,
    bbox: Extent3d,
    start: Point3,
    direction: Vec3,
    ray_zone_tol_3d: f64,
    answer_limit: Option<f64>,
    solve: impl FnMut(
        BrepEdit<'_>,
        Point3,
        TopologySolveOptions<'_>,
    ) -> Result<crate::geom::solution_array::SolutionArray<CacheObject>>,
) -> Result<RayFireResult> {
    ray_fire_split_vote(
        k,
        b,
        bbox,
        start,
        direction,
        ray_zone_tol_3d,
        answer_limit,
        SplitVertexVote::Refuse,
        true,
        solve,
    )
}

/// [`ray_fire`] over the B-rep's box `bbox`. `region_only` for a caller that asks for the start
/// point's region and can fire another ray (not upstream): a lone face hit at an edge is then
/// classed by the edge ([`shared_boundary_of_faces`]). A pick wants the face it met: with a wide
/// edge tolerance the edge is not what was clicked, and seen along its other face it would refuse
/// the only ray there is.
fn ray_fire_split_vote<'e>(
    k: &Kernel,
    b: impl Into<BrepEdit<'e>>,
    bbox: Extent3d,
    start: Point3,
    direction: Vec3,
    ray_zone_tol_3d: f64,
    answer_limit: Option<f64>,
    split_vote: SplitVertexVote,
    region_only: bool,
    mut solve: impl FnMut(
        BrepEdit<'_>,
        Point3,
        TopologySolveOptions<'_>,
    ) -> Result<crate::geom::solution_array::SolutionArray<CacheObject>>,
) -> Result<RayFireResult> {
    let mut b = b.into();
    let sphere = bbox.sphere_bound();
    let radius = sphere.radius;

    // let sVecs[0] = unit ray direction
    let ray_end = start + (2.0 * radius) * direction;
    let ray = (ray_end - start).unitize()?;

    // cast ray through Brep
    let best_sq = answer_limit.map_or(BIG_DOUBLE, |l| l * l);
    let vectors = [ray];
    let solutions = solve(
        b.reborrow(),
        start,
        TopologySolveOptions {
            operation: SolverOperation::Rayfire,
            requested: SolutionRequested::All,
            tolerance_3d: ray_zone_tol_3d,
            best_answer_so_far_sq: best_sq,
            opt_vectors: &vectors,
        },
    )?;

    let mut intersection = PointClassification::new(ray_zone_tol_3d);

    // Not upstream (#44192): a ray that runs along the face it starts on meets that face at its
    // start, which is refused below. A caller that reads the hit alone asks what the ray meets
    // next. The solve keeps the nearest hits, and none is nearer than the start, so what comes
    // after is asked for on its own.
    let start_tol = EFF_ZERO * (1.0 + start.max_dimension());
    let candidates: Vec<Solution<CacheObject>> = if split_vote == SplitVertexVote::KeepHit
        && runs_along_start(
            k,
            &mut b,
            &solutions,
            start,
            ray,
            start_tol,
            ray_zone_tol_3d,
        )? {
        let past = ray_zone_tol_3d.max(b.tolerance());
        next_face_hit(k, &mut b, start, ray, past)?
            .into_iter()
            .collect()
    } else {
        (0..solutions.len())
            .filter_map(|ii| solutions.get(ii).copied())
            .collect()
    };

    // when no intersections are found - set region = infiniteRegion
    let Some(first) = candidates.first() else {
        // But sometimes callers will set the infinite region to Null... [B111]
        let region = match b.infinite_region() {
            Some(r) => Some(r),
            None => b.region_list_head(),
        };
        intersection.set_class_object(PointClassType::Unknown, None);
        return Ok(RayFireResult {
            region,
            intersection,
        });
    };

    // check all solutions to find closest one with lowest dimensional object
    let mut best = *first;
    let scaled_zero = EFF_ZERO_SQRT * 100.0 * (1.0 + radius);
    let mut min_distance = best.start.solution_value;
    for &this in candidates.iter().skip(1) {
        let distance = this.start.solution_value;
        if distance < min_distance - scaled_zero {
            best = this;
            min_distance = distance;
        } else if distance - min_distance < scaled_zero {
            if distance < min_distance {
                min_distance = distance;
            }
            if this.num_variables < best.num_variables
                || (this.num_variables == best.num_variables
                    && distance < best.start.solution_value)
            {
                best = this;
            }
        }
    }

    // when ray solution distance is negative (the region is overwritten below)
    let mut region = None;
    if best.start.solution_value < -EFF_ZERO {
        region = b.infinite_region();
        intersection.set_class_object(PointClassType::Unknown, None);
    }

    // check solution tolerance for an error
    if best.start.solution_value < start_tol {
        return Err(SolidError::topology(
            OP,
            TopologyFailure::HitAtRayStart {
                distance: best.start.solution_value,
                tolerance: start_tol,
            },
        ));
    }
    let _ = region;

    // load best Ray Solution into output PointClassification
    let hit = cache_entity(best.objects[0].ok_or(null_deref("null solution object"))?)?;
    intersection.load_from_intersection(
        ray_zone_tol_3d,
        hit,
        &best.start,
        0,
        best.start.solution_value,
    )?;

    // Not upstream: a ray that meets the B-rep on a boundary shared by faces is classified
    // against that boundary, not against one of the faces it ends.
    if let EntityRef::Face(face) = hit {
        let scaled_zero = EFF_ZERO_SQRT * 100.0 * (1.0 + radius);
        let others: Vec<FaceId> = (0..solutions.len())
            .filter_map(|ii| solutions.get(ii))
            .filter(|this| {
                (this.start.solution_value - best.start.solution_value).abs() < scaled_zero
            })
            .filter(|this| this.num_variables == best.num_variables)
            .filter_map(|this| match this.objects[0].map(cache_entity) {
                Some(Ok(EntityRef::Face(f))) if f != face => Some(f),
                _ => None,
            })
            .collect();
        if !others.is_empty() || region_only {
            let point = start + best.start.solution_value * ray;
            if let Some(found) = shared_boundary_of_faces(k, &b, face, &others, point)? {
                intersection.set_class_object(found.class, Some(found.object));
                intersection.set_gap_3d(best.start.solution_value);
                intersection.set_t_param(found.parameter, false);
            }
        }
    }

    // Not upstream: the same boundary where only one of the faces ending there reports the ray,
    // or where `Plane::line_crossing` clamped a grazing hit onto the face's domain boundary
    // within `ray_zone_tol_3d + face_tol` so the surface point (`uv_param`) sits on a boundary edge
    // or vertex while `line_pnt` itself lies past `b.tolerance()`.
    let mut hit_tol = ray_zone_tol_3d;
    if let (PointClassType::Face, Some(EntityRef::Face(face))) =
        (intersection.point_class(), intersection.object())
    {
        let tolerance_3d = ray_zone_tol_3d.max(b.tolerance());
        let line_pnt = start + best.start.solution_value * ray;
        let srf_pnt = match face2::surface(&b, face)? {
            Some(surface) => native_failure(surface.evaluate_point(k, intersection.uv_param()))?,
            None => None,
        };
        let probes = [
            Some(line_pnt),
            srf_pnt.filter(|p| p.distance(line_pnt) > EFF_ZERO * (1.0 + line_pnt.max_dimension())),
        ];
        for probe in probes.into_iter().flatten() {
            let boundary = solve(
                b.reborrow(),
                probe,
                TopologySolveOptions {
                    operation: SolverOperation::Intersect,
                    requested: SolutionRequested::Single,
                    tolerance_3d,
                    best_answer_so_far_sq: 0.0,
                    opt_vectors: &[],
                },
            )?;
            if let Some(on) = boundary.get(0) {
                let object =
                    cache_entity(on.objects[0].ok_or(null_deref("null solution object"))?)?;
                if matches!(object, EntityRef::Edge(_) | EntityRef::Vertex(_)) {
                    intersection.load_from_intersection(
                        ray_zone_tol_3d,
                        object,
                        &on.start,
                        0,
                        best.start.solution_value,
                    )?;
                    intersection.set_gap_3d(best.start.solution_value);
                    hit_tol = tolerance_3d;
                    break;
                }
            }
        }
    }

    // make temporary [StartPoint,IntersectionPoint] line segement
    let end = start + best.start.solution_value * ray;
    let line = Curve::from(BSplineCurve::create_line_segment(3, start, end)?);
    let ivl = line.natural_interval();

    // (Not upstream) A hit that does not tell the start's region leaves the region unknown, not
    // the hit: a caller that reads the hit alone keeps it.
    let region = match ray_start_region(k, b.reborrow(), &line, &ivl, &intersection, ray, hit_tol) {
        Err(e) if split_vote == SplitVertexVote::KeepHit && leaves_region_unknown(&e) => None,
        sectored => sectored?,
    };

    // Not upstream (solidcraft#42130): where two solids of the B-rep lie on each other, the ray
    // meets a face of both at one place, and the hit is either's. Beside the one is void, and the
    // start can be in the other all the same: it is, if that one's face has it on its material side.
    let in_void = match region {
        Some(r) => b.region(r)?.is_void() == 1,
        None => false,
    };
    if in_void {
        let of_hit = solids_at(&b, intersection.object())?;
        let one_place = hit_tol.max(b.tolerance());
        for ii in 0..solutions.len() {
            let this = *solutions.get(ii).ok_or(null_deref("solution index"))?;
            let distance = this.start.solution_value;
            let object = cache_entity(this.objects[0].ok_or(null_deref("null solution object"))?)?;
            let EntityRef::Face(face) = object else {
                continue;
            };
            // a face of the solid that was hit is another side of it, met near its edge
            if (distance - best.start.solution_value).abs() > one_place
                || solids_at(&b, Some(object))?
                    .iter()
                    .any(|r| of_hit.contains(r))
            {
                continue;
            }
            let at = start + distance * ray;
            let mut other = PointClassification::new(ray_zone_tol_3d);
            if qface1::point_inside_face_edit(k, b.reborrow(), face, at, one_place)? {
                other.load_from_intersection(ray_zone_tol_3d, object, &this.start, 0, distance)?;
            } else {
                // on that face's boundary (a tube's seam) the edge's sectors tell the side, not
                // the face
                qface1::point_3d_classify_edit(
                    k,
                    b.reborrow(),
                    face,
                    at,
                    one_place,
                    true,
                    &mut other,
                    qface1::Point3dClassifyOptions::default(),
                )?;
                let (PointClassType::Edge, Some(EntityRef::Edge(e))) =
                    (other.point_class(), other.object())
                else {
                    continue;
                };
                if ray_grazes_edge(k, &b, e, other.t_param(), ray, hit_tol)? {
                    continue;
                }
                other.set_gap_3d(distance);
            }
            let beside = native_failure(local_curve_sector(
                k,
                b.reborrow(),
                &line,
                &ivl,
                OrientType::Opposite,
                &other,
            ))?;
            let Some(Some(r)) = beside else {
                continue;
            };
            if b.region(r)?.is_void() == 0 {
                return Ok(RayFireResult {
                    region: Some(r),
                    intersection: other,
                });
            }
        }
    }
    Ok(RayFireResult {
        region,
        intersection,
    })
}

/// Whether a ray from `start` along the unit `ray` runs along a face it starts on: one of the
/// faces at the `solutions` within `start_tol` of the start has `ray` square to its normal there.
/// So the ray leaves the start in that face's tangent plane, neither into the material behind it
/// nor away from it. `on_face` is how far `start` may lie from a face it is on. Not upstream.
///
/// # Errors
///
/// Those of the topology reads; port errors of the normal.
fn runs_along_start(
    k: &Kernel,
    b: &mut BrepEdit<'_>,
    solutions: &crate::geom::solution_array::SolutionArray<CacheObject>,
    start: Point3,
    ray: Vec3,
    start_tol: f64,
    on_face: f64,
) -> Result<bool> {
    let mut faces: Vec<FaceId> = Vec::new();
    for solution in (0..solutions.len()).filter_map(|ii| solutions.get(ii)) {
        if solution.start.solution_value >= start_tol {
            continue;
        }
        let object = cache_entity(solution.objects[0].ok_or(null_deref("null solution object"))?)?;
        faces.extend(match object {
            EntityRef::Face(f) => vec![f],
            EntityRef::Edge(e) => edge::faces(b, e, None)?,
            EntityRef::Vertex(v) => vertex::faces(b, v)?,
            _ => Vec::new(),
        });
    }
    faces.sort_unstable();
    faces.dedup();
    let within = on_face.max(b.tolerance());
    for f in faces {
        let normal = native_failure(crate::query::api_queries::face_normal_line_at_point(
            k,
            b.edit()?,
            f,
            start,
            within,
        ))?
        .flatten();
        if normal.is_some_and(|n| n.dot(ray).abs() <= EFF_ZERO_SQRT) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The first face the ray from `start` along the unit `ray` goes into or out of farther than `past`
/// from its start, or the first one along it that ends there, as the ray solve gives a hit; `None`
/// when there is none. A stretch along a face is no hit, its end at an edge or a vertex is
/// ([`qbrep::face_hits_and_ends`]). Not upstream.
///
/// # Errors
///
/// Those of [`qbrep::face_hits_and_ends`]; [`SolidError::InvalidInput`] for a hit face without a surface.
fn next_face_hit(
    k: &Kernel,
    b: &mut BrepEdit<'_>,
    start: Point3,
    ray: Vec3,
    past: f64,
) -> Result<Option<Solution<CacheObject>>> {
    let ray = qbrep::Ray::new(start, ray)?;
    let hits = qbrep::face_hits_and_ends(k, b, ray)?;
    let Some(hit) = hits.into_iter().find(|hit| hit.distance > past) else {
        return Ok(None);
    };
    let surface = face2::surface(b, hit.face)?.ok_or(null_deref("face without a surface"))?;
    let nearest = crate::query::api_queries::surface_closest_point(k, surface, hit.point)?;
    let uv = *nearest
        .uvs
        .first()
        .ok_or(null_deref("no surface point at the hit"))?;
    let mut found = Solution::new();
    found.solution_type = SolutionType::SingleValue;
    found.num_objects = 1;
    found.objects[0] = Some(CacheObject::Face(hit.face));
    found.num_variables = 2;
    found.start.solution_value = hit.distance;
    *found.start.param_mut(0)? = uv.x;
    *found.start.param_mut(1)? = uv.y;
    Ok(Some(found))
}

/// The region a ray's start lies in, read at its hit `hit` by stepping back from the end of
/// `line`, the ray's stretch from the start to the hit over `ivl` ([`local_curve_sector`]).
/// `ray` is the unit direction and `hit_tol` the tolerance the hit was found to.
///
/// # Errors
///
/// (Not upstream) Those [`leaves_region_unknown`] names, for a hit that does not tell the
/// region; those of [`ray_grazes_edge`], the edge's radial sectoring and
/// [`local_curve_sector`].
fn ray_start_region(
    k: &Kernel,
    mut b: BrepEdit<'_>,
    line: &Curve,
    ivl: &Extent1d,
    hit: &PointClassification<EntityRef>,
    ray: Vec3,
    hit_tol: f64,
) -> Result<Option<RegionId>> {
    if let (PointClassType::Edge, Some(EntityRef::Edge(e))) = (hit.point_class(), hit.object()) {
        // Not upstream (#22582): a ray that grazes a curved edge says nothing about the edge's
        // sectors, and the next ray is fired instead.
        if ray_grazes_edge(k, &b, e, hit.t_param(), ray, hit_tol)? {
            return Err(SolidError::query(OP, QueryFailure::TangentAlongEdge));
        }
        // Not upstream (solidcore#3662): a ray that reaches an edge in the surface of one of the
        // edge's faces says nothing about the edge's sectors either. Stepping back from the hit
        // runs in that surface, on the boundary between two sectors, where
        // `local_curve_sector`'s forced sectoring takes whichever side rounding gives; the
        // sectoring without the force finds the face coincident, and the next ray is fired
        // instead. A wire edge classifies by its region alone (`local_curve_sector`).
        if !edge::is_wire(&b, e)? {
            let sector = edge::find_radial_sector_of_curve(
                k,
                b.edit()?,
                e,
                hit.t_param(),
                line,
                ivl,
                OrientType::Opposite,
                false,
            )?;
            if sector.coincident_faceuse.is_some() {
                return Err(SolidError::query(OP, QueryFailure::RayAlongFace));
            }
        }
    }

    // Classify from the end of the ray -- the point on the Edge -- back towards
    // the ray point: Orientation is Opposite.
    local_curve_sector(k, b, line, ivl, OrientType::Opposite, hit)
}

/// The regions of material at the face, the edge or the vertex `object`: those its faces bound.
/// Not upstream.
fn solids_at(b: &Brep, object: Option<EntityRef>) -> Result<Vec<RegionId>> {
    let faces = match object {
        Some(EntityRef::Face(f)) => vec![f],
        Some(EntityRef::Edge(e)) => edge::faces(b, e, None)?,
        Some(EntityRef::Vertex(v)) => vertex::faces(b, v)?,
        _ => Vec::new(),
    };
    let mut out = Vec::new();
    for f in faces {
        for r in face2::face_side_regions(b, f)?.into_iter().flatten() {
            if b.region(r)?.is_void() == 0 && !out.contains(&r) {
                out.push(r);
            }
        }
    }
    Ok(out)
}

/// Whether `ray` (a unit direction) meets edge `e` of `b` at its curve parameter `t` too close
/// to the edge's tangent for the hit to say which side the ray crosses to. The hit is found
/// to the ray's tolerance `ray_zone_tol_3d`. Near a tangency the ray's distance to a curve of
/// curvature `kappa` grows as `s^2 kappa / 2` along an arc `s`, so the hit is fixed only to an
/// arc of `sqrt(2 tol / kappa)`, over which the tangent turns by `sqrt(2 tol kappa)`. A ray
/// with `sin theta <= sqrt(2 tol kappa)` to the tangent at the hit is therefore within that
/// uncertainty of the tangent at some point near it (or is a chord whose sagitta
/// `theta^2 / (2 kappa)` is at most `tol`). Its direction across the edge is then a rounding
/// error, and the edge's sectors would classify it either way. The edge's own tolerance is
/// not used: it says where the edge may lie, not how well the hit was found, and a large one
/// (a body the validity check is to report) would refuse rays that cross the edge.
/// A straight edge (`kappa = 0`) is grazed only along its own line, which
/// `radial_sector_of_curve_classify` refuses.
/// A wire edge, which classifies by its region alone, and an edge whose curve does not
/// evaluate there (the kernel's status) are not grazed.
///
/// # Errors
///
/// Those of the topology reads; port errors of the curve evaluation.
fn ray_grazes_edge(
    k: &Kernel,
    b: &Brep,
    e: EdgeId,
    t: f64,
    ray: Vec3,
    ray_zone_tol_3d: f64,
) -> Result<bool> {
    if edge::is_wire(b, e)? {
        return Ok(false);
    }
    let record = b.edge(e)?;
    let Some(curve) = record.curve.as_ref() else {
        return Ok(false);
    };
    let Some(derivatives) = native_failure(curve.evaluate(k, t, 2, true, true))? else {
        return Ok(false);
    };
    let (Some(&d1), Some(&d2)) = (derivatives.get(1), derivatives.get(2)) else {
        return Ok(false);
    };
    let speed = d1.length();
    if speed <= EFF_ZERO {
        return Ok(false);
    }
    let curvature = d1.cross(d2).length() / (speed * speed * speed);
    let sine = (d1 / speed).cross(ray).length();
    Ok(sine <= (2.0 * ray_zone_tol_3d * curvature).sqrt())
}

/// Runs `body` with the notification environment an [`ArenaNotifyState::new`] of `b` gives (a
/// default record for every object of `b`, an empty attribute store, no context), kept on the
/// kernel's reused record map (`Kernel::arena_notify_records`) as the stitch's glues and the
/// primitives' faces keep theirs (solidcraft#15786). Not upstream: a caller that edits a large
/// B-rep many times in a row, each edit with a state of its own, gave every object a record
/// for each edit, which is quadratic in the objects (solidcraft#32999: a skin's flat walls made
/// planes one by one). Reused, the records end exactly as `new` makes them
/// ([`ArenaNotifyState::reusing`]), and each edit costs what it changes.
///
/// # Errors
///
/// `body`'s.
pub fn with_reused_arena_env<T>(
    k: &mut Kernel,
    b: &mut Brep,
    body: impl FnOnce(&Kernel, &mut Brep, &mut NotifyEnv<'_>) -> Result<T>,
) -> Result<T> {
    let (tag, records) = crate::heal::stitch::p1::take_arena_records(k, b);
    let serial = k.context.issued_brep_serial(b.notify_identity());
    let mut state = ArenaNotifyState::reusing(records, b, serial);
    let r = {
        let mut env = state.env(None);
        body(k, b, &mut env)
    };
    k.arena_notify_records = (tag, state.into_records());
    r
}

// ---- geometry replacement -----------------------------------------------------------------

/// What [`replace_surface`] does with the face's old surface (`bAddToDeletedList`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OldSurface {
    /// `TRUE`: add it to the B-rep's deleted-surface list.
    AddToDeletedList,
    /// `FALSE`: delete it.
    Delete,
    /// `UNSURE`: neither; it is handed back.
    Keep,
}

/// `ReplaceSurface`: gives face `f` the surface `new_surface` (owned by the face) and
/// its natural UV domain, removes the face's UV trim curves, then disposes of the old
/// surface as `old` says and, with `create_uv_trim_curves` (upstream default `TRUE`),
/// rebuilds the UV trim curves. Returns the old surface for [`OldSurface::Keep`] and
/// the modified faces (`pOptFacesModified`: this face).
///
/// Composites were removed upstream: the face owning the old surface
/// (`pOld->GetFace()`) is the face itself.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a face without surface (upstream dereferences it);
/// [`SolidError::Unported`] from the callees of `SmFace::Notify` ([`face3::notify`]:
/// `GetUpwardEdgeuses`, `topology.face_p4`, for `POST_EDIT`), also reached through
/// [`face1::set_surface_notified`] and [`face1::remove_uv_trim_curves`], and of
/// `SmFace::CreateUVTrimCurves` ([`face3::create_uv_trim_curves`]).
#[allow(clippy::too_many_arguments)] // one upstream routine
pub fn replace_surface(
    k: &Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    f: FaceId,
    mut new_surface: Surface,
    face_ref: ObjectRef,
    old: OldSurface,
    create_uv_trim_curves: bool,
) -> Result<(Option<Surface>, Vec<FaceId>)> {
    // locals
    let new_domain = new_surface.natural_uv_domain_with_nurb(k)?;
    if b.face(f)?.surface.is_none() {
        return Err(null_deref("face without surface"));
    }
    // pTopFace = pOld->GetFace(): the surface's owner, `f` itself in the arena model
    let top_face = f;

    // inform the face
    face_notify(b, env, f, face_ref, NotifyOperation::PreEdit)?;

    // change surface<->owner pointers
    let _ = new_surface.set_owner(Some(face_ref));
    // the surfaces as the notification names them (issued by the caller's context)
    let surface_refs = match env.context.as_deref_mut() {
        Some(ctx) => {
            let new_ref = surface_identity(ctx, &mut new_surface)?;
            let old_ref = match b.face_mut(top_face)?.surface.as_mut() {
                Some(s) => Some(surface_identity(ctx, s)?),
                None => None,
            };
            [Some(new_ref), old_ref]
        }
        None => [None, None],
    };
    // calls SmFace::Notify(SM_NO_CHANGE_GEOMETRY, ..) which tells all Face SmEdgeuses
    // and SmVertexuses to delete all their cached data
    let old_surface = face1::set_surface_notified(
        k,
        b,
        env,
        top_face,
        face_ref,
        new_surface,
        false,
        surface_refs,
    )?;

    // default faceDomain to NewSurface Domain
    face2::set_uv_domain(b, top_face, &new_domain)?;

    // remove the isoparameter curves
    face1::remove_uv_trim_curves(b, top_face)?;

    // when asked - remember the modified faces
    let modified = vec![f];

    // inform the face
    face_notify(b, env, f, face_ref, NotifyOperation::PostEdit)?;

    // either remember, delete, or ignore the old surface
    let kept = match old {
        OldSurface::AddToDeletedList => {
            if let Some(s) = old_surface {
                b.add_deleted_surface(s);
            }
            None
        }
        OldSurface::Delete => None,
        OldSurface::Keep => old_surface,
    };

    // when asked - build new UVTrimCurves
    if create_uv_trim_curves {
        face_create_uv_trim_curves(k, b, env, top_face)?;
    }

    // all done
    Ok((kept, modified))
}

/// `ReplaceCurve(pEdge, pNewCurve)`: the B-rep's pre-edit notification,
/// `SmEdge::Replace3DCurve` (`SetCurve(curve, TRUE)`: the curve owned by the edge and
/// the edge's interval the curve's natural interval) and `SmEdge::RemoveUVTrimCurves`
/// (`ClearUVCaches`: the edge's pre-edit notification, every edge use's UV trim curve
/// deleted and its gap to the next edge use reset, every vertex use's vertex/edge gap
/// reset). The notifications go through the kernel's context with `stores`' records
/// and attributes.
///
/// # Errors
///
/// Those of the notifications and of `SmEdge::Replace3DCurve`;
/// [`SolidError::InvalidInput`] for an edge use without vertex use (upstream
/// dereferences it).
pub fn replace_curve(
    k: &mut Kernel,
    b: &mut Brep,
    e: EdgeId,
    curve: Curve,
    stores: &mut NotificationStores<'_>,
) -> Result<()> {
    NotifyState::from_kernel_stores(stores).with_kernel_env(k, |_k, env| {
        // notify the Brep
        let this = Some(NotifyArg::Object(brep_ref(b)));
        notify(b, env, None, NotifyOperation::PreEdit, [this, None, None])?;

        // change the edge (Replace3DCurve)
        edge::replace_3d_curve(b, e, Some(curve), env)?;

        // remove existing UVTrimCurves (ClearUVCaches)
        let edge_ref = (env.key_of)(EntityRef::Edge(e));
        let body = brep_ref(b);
        edge::notify(
            b,
            e,
            env,
            NotifyOperation::PreEdit,
            [Some(edge_ref), Some(body), None],
        )?;
        for eu in edge::edgeuses(b, e, None, None)? {
            let _ = eu1::set_uv_trim_curve(b, eu, UvTrimCurveArg::Null, 0.0, true, None)?;
            b.edgeuse_mut(eu)?.edge_ccw_edge_gap = EdgeEdgeGap::new();
        }
        for vu in edge::vertexuses(b, e, None)? {
            let vu = vu.ok_or(null_deref("edge use without vertex use"))?;
            b.vertexuse_mut(vu)?.vertex_edge_gap = VertexEdgeGap::new();
        }
        Ok(())
    })
}

/// The identity `surface` is notified under through `context` ([`Surface::notify_key`];
/// issued by `context` when it has none of its domain).
fn surface_identity(
    context: &mut crate::geom::context::Context,
    surface: &mut Surface,
) -> Result<ObjectRef> {
    let key = context.geometry_key(surface.notify_identity_slot())?;
    Ok(ObjectRef {
        type_code: surface.type_code(),
        key,
    })
}

// ---- topology construction ----------------------------------------------------------------

/// `pRegion` or, for `None`, `GetInfiniteRegion()` (`NULL` is dereferenced upstream).
fn region_or_infinite(b: &Brep, region: Option<RegionId>) -> Result<RegionId> {
    match region {
        Some(r) => {
            b.region(r)?;
            Ok(r)
        }
        None => b
            .infinite_region()
            .ok_or(null_deref("B-rep without infinite region")),
    }
}

/// `MakeShellVertexTopology`: a new vertex shell in `region` (the infinite region for
/// `None`) holding a new vertex (at the origin, with the B-rep's tolerance) through its
/// one vertex use. Returns `(shell, vertex)`.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] without infinite region; [`SolidError::NotFound`] for a
/// dangling region.
pub fn make_shell_vertex_topology(
    b: &mut Brep,
    region: Option<RegionId>,
) -> Result<(ShellId, VertexId)> {
    // Check for region default.
    let region = region_or_infinite(b, region)?;

    // First do allocation; put shell into region's shell list
    let s = b.add_shell_record(Shell {
        region: Some(region),
        ..Shell::default()
    })?;
    region_post_insert_shell(b, region, s)?;

    // Put vertex into brep's vertex list
    let v = b.add_vertex_record(Vertex::default())?;

    // Put vertexuse into vertex's list
    let vu = b.add_vertexuse_record(Vertexuse {
        vertex: Some(v),
        ..Vertexuse::default()
    })?;
    b.vertex_mut(v)?.vertexuses.insert(0, vu);

    // Link up shell and vertexuse
    shell_set_vertexuse(b, s, vu)?;
    b.vertexuse_mut(vu)?.owner = VertexuseOwner::Shell(Some(s));

    // Set tolerance
    let tol = b.tolerance();
    vertex::set_tolerance(b, v, tol, true, true)?;
    Ok((s, v))
}

/// The new edge's records: an edge with two edge uses, each with a vertex use at
/// `start` / `end`, the first the primary edge use (start to end), both wire edge uses
/// of `shell`.
fn link_new_wire_edge(b: &mut Brep, start: VertexId, end: VertexId) -> Result<(EdgeId, EdgeuseId)> {
    // Put edge into brep's edge list
    let e = b.add_edge_record(Edge {
        vertices: [start, end],
        edgeuses: Vec::new(),
        interval: Extent1d::new(),
        tolerance: 0.0,
        curve: None,
    })?;

    // Put VU1 into existing vertex list and VU2 into new vertex
    let vu1_ = b.add_vertexuse_record(Vertexuse {
        vertex: Some(start),
        ..Vertexuse::default()
    })?;
    b.vertex_mut(start)?.vertexuses.push(vu1_);
    let vu2_ = b.add_vertexuse_record(Vertexuse {
        vertex: Some(end),
        ..Vertexuse::default()
    })?;
    b.vertex_mut(end)?.vertexuses.push(vu2_);

    // Put EU1 and EU2 into edge - Make EU1 the Primary Edgeuse
    let eu_1 = b.add_edgeuse_record(Edgeuse {
        edge: Some(e),
        ..Edgeuse::default()
    })?;
    let eu_2 = b.add_edgeuse_record(Edgeuse {
        edge: Some(e),
        ..Edgeuse::default()
    })?;
    b.edge_mut(e)?.edgeuses = vec![eu_1, eu_2];

    // Attach vertexuses to edgeuses
    for (eu, vu) in [(eu_1, vu1_), (eu_2, vu2_)] {
        b.edgeuse_mut(eu)?.vertexuse = Some(vu);
        b.vertexuse_mut(vu)?.owner = VertexuseOwner::Edgeuse(Some(eu));
    }
    Ok((e, eu_1))
}

/// Makes vertex shell `s` the wire shell of `eu` (deleting its vertex use) when it is
/// a vertex shell, and gives both edge uses of `e` the shell.
fn attach_wire_edge(b: &mut Brep, s: ShellId, e: EdgeId, eu: EdgeuseId) -> Result<()> {
    // If start shell was shell vertex make it a wire edge with pointer to newE.
    if shell_is_vertex_shell(b, s)? {
        let vu = shell_vertexuse(b, s)?;
        delete_vertexuse(b, vu)?;
        shell_set_wire_edgeuse(b, s, eu)?;
    }

    // Assign shells to edgeuses
    for eu in b.edge(e)?.edgeuses.clone() {
        b.edgeuse_mut(eu)?.owner = EdgeuseOwner::Shell(Some(s));
    }
    Ok(())
}

/// Removes vertex use `vu` from its vertex's list and deletes it
/// (`pVU->GetVertex()->Remove(pVU)`, `delete pVU`: its record leaves the arena).
fn delete_vertexuse(b: &mut Brep, vu: VertexuseId) -> Result<()> {
    let v = b
        .vertexuse(vu)?
        .vertex
        .ok_or(null_deref("vertex use without vertex"))?;
    b.vertex_mut(v)?.vertexuses.retain(|&x| x != vu);
    b.remove_vertexuse_record(vu)?;
    Ok(())
}

/// `MakeEdgeVertexTopology`: a new wire edge in `region` (the infinite region for
/// `None`) from `start` to a new vertex, in the shell of `start` in the region (a
/// vertex shell becomes a wire shell). Returns `(edge, new vertex)`.
///
/// # Errors
///
/// `SM_ERR` when `start` has no shell in the region; [`SolidError::InvalidInput`]
/// without infinite region or where upstream dereferences null (a vertex shell without
/// vertex use); [`SolidError::NotFound`] for a dangling id.
pub fn make_edge_vertex_topology(
    b: &mut Brep,
    region: Option<RegionId>,
    start: VertexId,
) -> Result<(EdgeId, VertexId)> {
    b.vertex(start)?;

    // Check for region default.
    let region = region_or_infinite(b, region)?;

    // Find the shell corresponding to the region from the Start vertex.
    let s = vertex::shell_in_region(b, start, Some(region))?.ok_or_else(|| {
        SolidError::topology(OP, TopologyFailure::VertexNotInRegion { at_end: false })
    })?;

    // Put Vertex into Brep's vertex list and edge into edge list
    let new_v = b.add_vertex_record(Vertex::default())?;
    let (e, eu) = link_new_wire_edge(b, start, new_v)?;
    attach_wire_edge(b, s, e, eu)?;
    Ok((e, new_v))
}

/// `MakeEdgeTopology`: a new wire edge in `region` (the infinite region for `None`)
/// from `start` to `end`. When the vertices are in different shells of the region the
/// end shell is merged into the start shell (a vertex shell is always the one
/// removed: its vertex use is deleted, else its children are transferred), removed
/// and deleted (`delete pEndShell`: [`shell::destroy`] under `env`). The edge has no
/// curve.
///
/// # Errors
///
/// `SM_ERR` when a vertex has no shell in the region; [`SolidError::InvalidInput`]
/// without infinite region or where upstream dereferences null (a vertex shell without
/// vertex use, a shell without region); those of `TransferChildrenTo`
/// ([`shell::transfer_children`]) and of the shell's destruction
/// ([`shell::destroy`]); [`SolidError::NotFound`] for a dangling id.
pub fn make_edge_topology(
    k: &mut Kernel,
    b: &mut Brep,
    region: Option<RegionId>,
    start: VertexId,
    end: VertexId,
    env: &mut NotifyEnv<'_>,
) -> Result<EdgeId> {
    b.vertex(start)?;
    b.vertex(end)?;

    // Check for region default.
    let region = region_or_infinite(b, region)?;

    // Find the shells corresponding to the region from the Start vertex and end vertex.
    let mut start_shell = vertex::shell_in_region(b, start, Some(region))?.ok_or_else(|| {
        SolidError::topology(OP, TopologyFailure::VertexNotInRegion { at_end: false })
    })?;
    let mut end_shell = vertex::shell_in_region(b, end, Some(region))?.ok_or_else(|| {
        SolidError::topology(OP, TopologyFailure::VertexNotInRegion { at_end: true })
    })?;

    // Transfer stuff from end shell to start shell if they are different.
    if shell_is_vertex_shell(b, start_shell)? && !shell_is_vertex_shell(b, end_shell)? {
        // If we have a shell vertex then make sure that is the one which gets removed.
        core::mem::swap(&mut start_shell, &mut end_shell);
    }

    if start_shell != end_shell {
        let mut remove_end = true;
        if shell_is_vertex_shell(b, end_shell)? {
            let vu = shell_vertexuse(b, end_shell)?;
            delete_vertexuse(b, vu)?;
            shell_clear_members(b, end_shell)?;
        } else if b.shell(start_shell)?.is_wire_shell() && b.shell(end_shell)?.is_faceuse_shell() {
            // WR-585 (fork tangency-labs/smlib@be8ac73): the faceuse shell takes the wire
            // shell's wires and its place in the region, and the wire shell goes, instead
            // of moving every face use into the wire shell.
            let reg = shell_region(b, start_shell)?.ok_or(null_deref("shell without region"))?;
            shell_transfer_children(k, b, start_shell, end_shell)?;
            shell::region_remove_shell(b, reg, end_shell)?;
            region_insert_shell_after(b, reg, end_shell, start_shell)?;
            shell::region_remove_shell(b, reg, start_shell)?;
            shell::destroy(k, b, start_shell, env)?;
            start_shell = end_shell;
            remove_end = false;
        } else {
            shell_transfer_children(k, b, end_shell, start_shell)?;
        }
        if remove_end {
            region_remove_shell(b, end_shell)?;
            // delete pEndShell (SmBrep.cpp:13724): ~SmShell, ported as shell::destroy
            shell::destroy(k, b, end_shell, env)?;
        }
    }

    let (e, eu) = link_new_wire_edge(b, start, end)?;
    attach_wire_edge(b, start_shell, e, eu)?;
    Ok(e)
}

// ---- more unported callees ----------------------------------------------------------------

/// `SmShell::GetRegion` (`m_pListOwner`, kept on the shell record).
fn shell_region(b: &Brep, s: ShellId) -> Result<Option<RegionId>> {
    Ok(b.shell(s)?.region)
}

/// `pFace->Notify(operation, pFace, this, NULL)` ([`face3::notify`]; upstream ignores
/// the status). `face_ref` is the face's identity. No trimmed surface cache is passed:
/// B-rep surfaces carry no object cache (the caller-held caches of
/// [`delete_stale_caches`] are not threaded here), so `PRE_EDIT`'s cache flag has
/// nothing to mark.
fn face_notify(
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    f: FaceId,
    face_ref: ObjectRef,
    operation: NotifyOperation,
) -> Result<()> {
    let data = [Some(face_ref), Some(brep_ref(b)), None];
    ignore_status(face3::notify(b, f, env, None, operation, data))
}

/// `SER(pTopFace->CreateUVTrimCurves(TRUE, NULL, NULL, ..))`
/// ([`face3::create_uv_trim_curves_notified`]: its UV trim curve edits notify through
/// `env`; the gap statistics are dropped).
fn face_create_uv_trim_curves(
    k: &Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    f: FaceId,
) -> Result<()> {
    face3::create_uv_trim_curves_notified(k, b, f, true, None, Some(env)).map(|_| ())
}

/// `pRegion->PostInsert(pShell)`: the new shell goes to the tail of the region's shell
/// list (`SmOwningTopology::PostInsert`, inline in `SmOwningTopology.h`; the list of
/// [`crate::topology::Region::shells`], as `topology::brep::p6` inserts a face shell).
/// The shell's owner (`m_pListOwner`) is already the region.
fn region_post_insert_shell(b: &mut Brep, r: RegionId, s: ShellId) -> Result<()> {
    b.region_mut(r)?.shells.push(s);
    b.shell_mut(s)?.region = Some(r);
    Ok(())
}

/// `pRegion->InsertAfter(pShell, pAfter)` (`SmOwningTopology::InsertAfter`): puts
/// `s` into the region's shell list just after `after` and makes the region its owner
/// (WR-585's opt-in only; not in the pinned upstream's `MakeEdgeTopology`).
///
/// # Errors
/// `InvalidInput` when `after` is not in the region's list, and dangling ids.
fn region_insert_shell_after(b: &mut Brep, r: RegionId, s: ShellId, after: ShellId) -> Result<()> {
    b.shell(s)?;
    let list = &mut b.region_mut(r)?.shells;
    let at = list
        .iter()
        .position(|&x| x == after)
        .ok_or(SolidError::invalid_input(
            OP,
            "shell to insert after is not in the region",
        ))?;
    list.insert(at + 1, s);
    b.shell_mut(s)?.region = Some(r);
    Ok(())
}

/// `pShell->GetRegion()->Remove(pShell)` ([`shell::region_remove_shell`]); the status
/// is ignored upstream, so a shell missing from its region's list (`SM_ERR`, the
/// port's [`SolidError::InvalidInput`]) goes on. A shell without region is a null
/// dereference.
fn region_remove_shell(b: &mut Brep, s: ShellId) -> Result<()> {
    let r = shell_region(b, s)?.ok_or(null_deref("shell without region"))?;
    match shell::region_remove_shell(b, r, s) {
        Err(SolidError::InvalidInput { .. } | SolidError::PortInvariant { .. }) | Ok(()) => Ok(()),
        Err(e) => Err(e),
    }
}

/// `SmShell::IsVertexShell` (`m_tShellType == SmVertexuse_TYPE`).
fn shell_is_vertex_shell(b: &Brep, s: ShellId) -> Result<bool> {
    Ok(b.shell(s)?.is_vertex_shell())
}

/// The vertex use of vertex shell `s` (`(SmVertexuse*)pShell->m_pList`); a NULL list
/// (or a list of another class) is dereferenced upstream.
fn shell_vertexuse(b: &Brep, s: ShellId) -> Result<VertexuseId> {
    match b.shell(s)?.members {
        ShellMembers::Vertexuse(vu) => Ok(vu),
        _ => Err(null_deref("vertex shell without vertex use")),
    }
}

/// Makes `s` a vertex shell of `vu` (`m_tShellType = SmVertexuse_TYPE`,
/// `m_pList = pNewVU`; `UpdateListSize` has no Rust counterpart).
fn shell_set_vertexuse(b: &mut Brep, s: ShellId, vu: VertexuseId) -> Result<()> {
    let shell = b.shell_mut(s)?;
    shell.shell_type = ShellType::Vertex;
    shell.members = ShellMembers::Vertexuse(vu);
    Ok(())
}

/// Makes `s` the wire shell of `eu` (`m_pList = NULL`, `m_tShellType =
/// SmEdgeuse_TYPE`, `m_pList = pNewEU1`).
fn shell_set_wire_edgeuse(b: &mut Brep, s: ShellId, eu: EdgeuseId) -> Result<()> {
    let shell = b.shell_mut(s)?;
    shell.shell_type = ShellType::Wire;
    shell.members = ShellMembers::Edgeuse(eu);
    Ok(())
}

/// Empties shell `s` (`m_pList = NULL`; the type is left, as upstream).
fn shell_clear_members(b: &mut Brep, s: ShellId) -> Result<()> {
    b.shell_mut(s)?.members = ShellMembers::Empty;
    Ok(())
}

/// `SER(pFrom->TransferChildrenTo(pTo, NULL))` ([`shell::transfer_children`] without
/// wire-edge candidates).
fn shell_transfer_children(k: &mut Kernel, b: &mut Brep, from: ShellId, to: ShellId) -> Result<()> {
    shell::transfer_children(k, b, from, to, None)
}

// ---- merging curves into faces ------------------------------------------------------------

/// What [`merge_curves_on_surface`] needs of the caller's classification handles, on
/// top of [`CurveOnClassifyObjects`](crate::query::face::p2::CurveOnClassifyObjects) (which includes [`ClassGeometry`]) and
/// [`MergeIntervalBrep`]: the adapter holds the B-rep the curves merge into, which
/// upstream's `MergeIntervals` edits through the classification's topology pointers.
pub trait MergeCurvesObjects<O: ClassObject>:
    CurveOnClassifyBrep<O> + MergeIntervalBrep<O>
{
    /// The edge behind an edge handle (an interval's `m_vMid.GetObject()`).
    fn edge_of(&self, object: O) -> Option<EdgeId>;
    /// The face behind a face handle (a new face of `MergeIntervals`).
    fn face_of(&self, object: O) -> Option<FaceId>;
}

/// The options of [`merge_curves_on_surface`].
#[derive(Debug, Clone, Copy)]
pub struct MergeCurvesOptions<O> {
    /// `bUseProjection` (default `FALSE`): project for intersections to allow for
    /// tolerances.
    pub use_projection: bool,
    /// `pOptIntersectionSurface` (default `NULL`): the other surface when the curves
    /// come from surface/surface intersections.
    pub intersection_surface: Option<O>,
    /// `bUVSpaceOkay` (default `TRUE`): try UV space classification in dodgy tolerant
    /// 3D cases.
    pub uv_space_okay: bool,
}

impl<O> Default for MergeCurvesOptions<O> {
    fn default() -> Self {
        Self {
            use_projection: false,
            intersection_surface: None,
            uv_space_okay: true,
        }
    }
}

/// What [`merge_curves_on_surface`] made.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MergedCurves {
    /// `rNewFaces`: the faces split off (not the original face).
    pub new_faces: Vec<FaceId>,
    /// `rEdges`: the edges the curves classify to, new or existing, in curve order.
    pub edges: Vec<EdgeId>,
}

/// `MergeCurvesOnSurface`: merges the 3D `curves` (with optional UV curves
/// `uv_curves`, one entry per curve, `None` for upstream's null entry; used on the first
/// face only) lying on the surface of `face` into the
/// face, splitting it (and the faces split off it) into new faces. Curves shorter than
/// `tolerance` are skipped. Each curve is classified against each face
/// in place ([`curve_on_classify_mut`]), coincident-maybe intervals are squeezed, the
/// intervals are merged into the B-rep `objects` holds ([`crate::query::face::p2::FaceBrep::brep`], edited through
/// [`MergeIntervalBrep`]; a failed merge is ignored, as upstream \[B674\]) and the edges
/// the curve classifies to are collected. The context's `DoingBoolean` flag is set for
/// the duration.
///
/// # Errors
///
/// `SM_ERR` when editing is not enabled or a coincident-maybe test is `UNSURE`;
/// errors of the classification; [`SolidError::InvalidInput`] for a curve handle that
/// does not resolve or a missing UV curve; those of `ConnectIntervals` and
/// `MergeIntervals`; [`SolidError::Unported`] from the curve classification constructor
/// (its `ReSet`, `intersect.curve_class_p2`), from `AreCoincidentMaybe`'s edge branch,
/// and from the graph edits `MergeIntervals` defers.
#[allow(clippy::too_many_arguments)]
pub fn merge_curves_on_surface<O: ClassObject + Copy>(
    k: &mut Kernel,
    objects: &mut impl MergeCurvesObjects<O>,
    face: FaceId,
    tolerance: f64,
    curves: &[O],
    uv_curves: Option<&[Option<O>]>,
    options: MergeCurvesOptions<O>,
) -> Result<MergedCurves> {
    // check state - m_bEditingEnabled must be on
    if !objects.brep().editing_enabled() {
        return Err(SolidError::topology(OP, TopologyFailure::EditingDisabled));
    }

    let saved = k.context.doing_boolean();
    k.context.set_doing_boolean(true);
    let res = merge_curves_body(k, objects, face, tolerance, curves, uv_curves, options);
    k.context.set_doing_boolean(saved);
    res
}

#[allow(clippy::too_many_arguments)]
fn merge_curves_body<O: ClassObject + Copy>(
    k: &mut Kernel,
    objects: &mut impl MergeCurvesObjects<O>,
    face: FaceId,
    tolerance: f64,
    curves: &[O],
    uv_curves: Option<&[Option<O>]>,
    options: MergeCurvesOptions<O>,
) -> Result<MergedCurves> {
    let mut out = MergedCurves::default();
    let surface = objects.face_surface(face);

    // init queue of Faces to be merged with curves - later, gets children faces when
    // pFace is split
    let mut faces_to_merge = vec![face];

    // iter every input curve - check to see if the curves need to be split
    for (ii, &curve_h) in curves.iter().enumerate() {
        let curve = ClassGeometry::curve(&*objects, curve_h)
            .ok_or(null_deref("unresolved curve handle"))?;

        // skip very short curves (gwc:this is tolerance bug waiting to happen)
        let natural = curve.natural_interval();
        if curve.approximate_length(k, &natural, 10, false)?.0 < tolerance {
            continue;
        }

        // for every face that could be split by curves
        let mut jj = 0;
        while jj < faces_to_merge.len() {
            let f = *faces_to_merge.get(jj).ok_or(null_deref("face queue"))?;

            // on first face iter - get UVCurve if given
            let uv_curve = match (uv_curves, jj) {
                (Some(uv), 0) => *uv.get(ii).ok_or(null_deref("missing UV curve"))?,
                _ => None,
            };

            // classify the curve against the surface->Face
            let mut cc = new_curve_classification(k, curve_h, &natural, uv_curve, tolerance)?;

            // for SSS_XSect refinement
            cc.set_intersect_data(surface, options.intersection_surface, None, true, None);

            // classify the curve against the surface->Face
            let _modified = curve_on_classify_mut(
                k,
                f,
                objects,
                true,
                &mut cc,
                options.use_projection,
                false,
                options.uv_space_okay,
            )?;

            // First remove coincident maybe segments from every classification segment
            let mut kk = 0;
            while kk < cc.size() {
                // squeeze coincident maybe intervals
                let (coin, pos) = cc.are_coincident_maybe(k, &*objects, &cc, kk, false)?;
                if coin == CoincidentMaybe::Unsure {
                    // This signals an unrecoverable error.
                    return Err(SolidError::topology(
                        OP,
                        TopologyFailure::CoincidenceUndecided,
                    ));
                }
                if coin == CoincidentMaybe::Fixable {
                    connect_intervals(&mut cc, kk, pos)?;
                }
                kk += 1;
            }

            // merge classified intersection curve segments into this Brep
            // Don't SER on failure for one curve. Merge the rest. [B674]
            // (the new faces made before a failure are kept, as upstream's list)
            let (new_faces, r) = merge_intervals(k, objects, &mut cc)?;
            if let Err(e) = r {
                if e.is_unported_or_cancelled() {
                    return Err(e);
                }
            }

            // save new faces and intersection segments that classify to edges in output
            // arrays
            out.new_faces.extend_from_slice(&new_faces);
            let at = jj + 1;
            faces_to_merge.splice(at..at, new_faces.iter().copied());
            jj += new_faces.len();

            // place all edges classifying to input curve into rEdges output array
            for ivl in cc.intervals() {
                if ivl.mid.point_class() == PointClassType::Edge {
                    let e = ivl
                        .mid
                        .object()
                        .and_then(|o| objects.edge_of(o))
                        .ok_or(null_deref("edge interval without edge"))?;
                    out.edges.push(e);
                }
            }
            jj += 1;
        }
    }

    // all done
    Ok(out)
}

/// `SmCurveClassification(pCurve, pCurve->GetNaturalInterval(), pUVCurve, d3DTolerance,
/// 20, aData, FALSE, TRUE)` ([`CurveClassification::with_curve`]; `aData` is not
/// modelled, see `intersect.curve_class_p1`).
fn new_curve_classification<O: ClassObject + Copy>(
    k: &Kernel,
    curve: O,
    interval: &Extent1d,
    uv_curve: Option<O>,
    tolerance: f64,
) -> Result<CurveClassification<O>> {
    CurveClassification::with_curve(
        k,
        &ClassificationInit {
            curve: Some(curve),
            interval: *interval,
            uv_curve,
            // the SmZoneTol3d argument from the plain double
            src_zone_tol_3d: zone_tol3d(k, tolerance),
            opt_data_size: 20,
            is_curve_owned: false,
            is_curve_current: true,
            surface1: None,
            surface2: None,
            uv_curve2: None,
            ti: None,
        },
    )
}

/// `SER(ConnectIntervals(index, ePos, FALSE))` (`SmBrep.cpp:22072`;
/// [`CurveClassification::connect_intervals`]).
fn connect_intervals<O: ClassObject>(
    cc: &mut CurveClassification<O>,
    index: usize,
    pos: IntervalPosition,
) -> Result<()> {
    cc.connect_intervals(index, pos, false)
}

/// `MergeIntervals(&newFaces, NULL, NULL, pFace)` (unit `intersect.curve_class_p5`,
/// `bVerticesOnly` default `FALSE`; the debug-only face argument is not passed): the new
/// faces, also those made before a failure (upstream's list is filled as faces are
/// made), with its status.
fn merge_intervals<O: ClassObject + Copy>(
    k: &mut Kernel,
    objects: &mut impl MergeCurvesObjects<O>,
    cc: &mut CurveClassification<O>,
) -> Result<(Vec<FaceId>, Result<()>)> {
    let (merged, r) = match cc.merge_intervals_mut_with_partial(k, objects, false) {
        Ok(m) => (m, Ok(())),
        Err(e) => (*e.merged, Err(e.error)),
    };
    let faces = merged
        .faces
        .into_iter()
        .map(|o| {
            objects
                .face_of(o)
                .ok_or(null_deref("new face handle without face"))
        })
        .collect::<Result<_>>()?;
    Ok((faces, r))
}

// ---- mating a lamina edge -----------------------------------------------------------------

/// The B-spline of a curve (`SM_CAST_PTR(SmBSplineCurve, ..)`, `NER` on failure).
fn into_bspline(c: Curve) -> Result<BSplineCurve> {
    match c.into_kind() {
        CurveKind::BSpline(b) => Ok(b),
        // (an intersection curve: no owner yet)
        _ => Err(SolidError::topology(
            OP,
            TopologyFailure::CurveNotBSpline { entity: None },
        )),
    }
}

/// `CreateExtendedCurve(.., SM_CT_G1, .., TRUE)` then `RemoveExtraKnots(SM_EFF_ZERO_SQRT
/// / 100)`; upstream dereferences the null curve of an extension inside the interval.
fn extended_uv_curve(uv: &BSplineCurve, parameter: f64) -> Result<BSplineCurve> {
    let mut ext = uv
        .create_extended_curve(parameter, ContinuityType::G1, true)?
        .ok_or(null_deref("extension parameter inside the curve"))?;
    ext.remove_extra_knots(EFF_ZERO_SQRT / 100.0)?;
    Ok(ext)
}

/// The first (`first`) or last solution of `extended` intersected with `other`.
fn uv_curve_hit(
    k: &Kernel,
    extended: &BSplineCurve,
    other: &Curve,
    tol: f64,
    first: bool,
) -> Result<Option<Solution<ObjectHandle>>> {
    let ext = Curve::from(extended.clone());
    let sols = ext.global_curve_intersect::<ObjectHandle>(
        k,
        &extended.natural_interval(),
        other,
        &other.natural_interval(),
        tol,
        &CurveIntersectOptions::default(),
    )?;
    let n = sols.len();
    if n == 0 {
        return Ok(None);
    }
    Ok(sols.get(if first { 0 } else { n - 1 }).copied())
}

/// `SetCurve(curve, TRUE)` and `curve->SetOwner(edge)`.
fn give_edge_curve(
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    e: EdgeId,
    mut curve: Curve,
) -> Result<()> {
    let this = (env.key_of)(EntityRef::Edge(e));
    // the owner change is delivered by SmObject::Notify when the curve has an
    // identity; a new curve has none here
    let _ = curve.set_owner(Some(this), Some(brep_ref(b)));
    let opts = SetCurveOptions {
        delete_old_curve: true,
        ..SetCurveOptions::default()
    };
    let _ = edge::set_curve(b, e, Some(curve), opts, env, [None, None])?;
    Ok(())
}

/// `MateLaminaEdgeToSurface`: moves lamina edge `lamina` (whose neighbours in its loop
/// are lamina or seam edges) onto `mating`: the face's surface is extended by
/// `surface_extension_factor` (upstream default 1.5) times the largest distance of 21
/// edge points from the (extended, for a plane) mating surface, the two neighbours'
/// UV trim curves are extended, and the intersection curve meeting both becomes the
/// edge's curve, with the neighbours trimmed or lifted from their extended UV curves.
/// The face takes the extended surface when the new UV curves leave its surface's
/// domain. Nothing happens when the edge is already on the surface (distance below
/// `SM_EFF_ZERO`) or a trim of an extended neighbour curve fails.
/// `uv_curve_extension_factor` is unused upstream.
///
/// # Errors
///
/// `SM_ERR` when editing is disabled, the edge or a neighbour is not lamina (nor seam),
/// or no intersection curve meets both extended curves; errors of the geometry calls;
/// [`SolidError::InvalidInput`] where upstream dereferences null;
/// [`SolidError::Unported`] from the callees of `SmFace::Notify` ([`face3::notify`]);
/// those of `SmEdgeuse::GetOrCreateUVTrimCurve` / `NormalizedEvaluate`
/// ([`crate::topology::edgeuse::p3`]) and of [`replace_surface`].
#[allow(clippy::too_many_lines)]
pub fn mate_lamina_edge_to_surface(
    k: &Kernel,
    b: &mut Brep,
    env: &mut NotifyEnv<'_>,
    lamina: EdgeId,
    mating: &Surface,
    surface_extension_factor: f64,
    uv_curve_extension_factor: f64,
) -> Result<()> {
    let _ = uv_curve_extension_factor;
    // check state - m_bEditingEnabled must be on
    if !b.editing_enabled() {
        return Err(SolidError::topology(OP, TopologyFailure::EditingDisabled));
    }

    // no work - not lamina edge
    if !eu1::edge_is_lamina(b, lamina)? {
        return Err(SolidError::topology(OP, TopologyFailure::NotLamina));
    }

    let eu = eu1::primary_edgeuse(b, lamina)?.ok_or(null_deref("edge without edge use"))?;
    let face = eu1::face(b, eu)?.ok_or_else(|| {
        Failure::new(
            OP,
            TopologyFailure::Defect {
                why: "the lamina edge's edge use has no face, though a lamina edge bounds one \
                      face, whose loop holds its edge use",
            },
        )
        .with_status(SM_ERR_NULL_POINTER)
        .into_error()
    })?;
    let face_ref = (env.key_of)(EntityRef::Face(face));
    face_notify(b, env, face, face_ref, NotifyOperation::PreEdit)?;

    // no work - CW and CCW neighbors are not lamina or Seam edges
    if b.face(face)?.surface.is_none() {
        return Err(null_deref("face without surface"));
    }
    let eu_ccw = b
        .edgeuse(eu)?
        .ccw
        .ok_or(null_deref("edge use without CCW"))?;
    let e_ccw = b
        .edgeuse(eu_ccw)?
        .edge
        .ok_or(null_deref("edge use without edge"))?;
    if !eu1::edge_is_lamina(b, e_ccw)? && !edge::is_seam_of_surface(k, b, e_ccw, face)? {
        return Err(SolidError::topology(
            OP,
            TopologyFailure::LaminaNeighbourBound,
        ));
    }
    let eu_cw = b.edgeuse(eu)?.cw.ok_or(null_deref("edge use without CW"))?;
    let e_cw = b
        .edgeuse(eu_cw)?
        .edge
        .ok_or(null_deref("edge use without edge"))?;
    if !eu1::edge_is_lamina(b, e_cw)? && !edge::is_seam_of_surface(k, b, e_cw, face)? {
        return Err(SolidError::topology(
            OP,
            TopologyFailure::LaminaNeighbourBound,
        ));
    }

    // Create an extended mating surface if it is a plane
    let mut ext_mating = mating.clone();
    if let SurfaceKind::Plane(p) = ext_mating.kind_mut() {
        let mut domain = p.step_uv_domain();
        domain.expand_absolute(domain.size().length() * surface_extension_factor);
        // status ignored
        if let Err(e) = p.adjust_step_uv_domain(&domain) {
            if e.is_unported_or_cancelled() {
                return Err(e);
            }
        }
    }
    let mating_domain = ext_mating.natural_uv_domain_with_nurb(k)?;

    // The first thing to do is to create an extended surface based on the distance the
    // edge is from the surface. Take 20 points to get an approximate distance
    let ivl = b.edge(lamina)?.interval;
    let mut max_dist = 0.0;
    {
        let e_curve = b
            .edge(lamina)?
            .curve
            .as_ref()
            .ok_or(null_deref("edge without curve"))?;
        for j in 0..=20u32 {
            let edge_pnt = e_curve.evaluate_point(k, ivl.evaluate(f64::from(j) / 20.0))?;
            // (only the distance is read: no handle for the surface)
            let sols = ext_mating.global_point_solve::<ObjectHandle>(
                k,
                None,
                &mating_domain,
                SolverOperation::Minimize,
                edge_pnt,
                EFF_ZERO_SQRT,
                None,
                SolutionRequested::All,
            )?;
            let s0 = sols
                .get(0)
                .ok_or(null_deref("point solve without solution"))?;
            if s0.start.solution_value > max_dist {
                max_dist = s0.start.solution_value;
            }
        }
    }

    // If the dMaxDist is 0 then we don't have to do any work.
    if max_dist < EFF_ZERO {
        return Ok(());
    }

    // Extend surface by dMaxDist*dSurfaceExtensionFactor
    let orig_domain;
    let mut ext_surface = {
        let surf = b
            .face(face)?
            .surface
            .as_ref()
            .ok_or(null_deref("face without surface"))?;
        orig_domain = surf.natural_uv_domain_with_nurb(k)?;
        let ext_dist = max_dist * surface_extension_factor;
        if ext_dist < 0.0 {
            // upstream: N_SrfExtendByDist never returns for a negative distance (HANG-18)
            return Err(SolidError::invalid_input(
                OP,
                "negative surface extension distance",
            ));
        }
        surf.extended_sides(
            k,
            &crate::surface::side::BoxSide::ALL,
            crate::surface::extend::Continuity::Ruled,
            ext_dist,
        )?
        .surface
    };
    let ext_domain = ext_surface.natural_uv_domain_with_nurb(k)?;

    // Create extended UV curves (temp copies of the UV trim curves)
    let uv_ccw = uv_trim_curve_copy(k, b, eu_ccw)?;
    let uv_cw = uv_trim_curve_copy(k, b, eu_cw)?;

    let curve_extension_factor = 10.0; // Curve Extension Factor
    let ccw_ivl = uv_ccw.natural_interval();
    let ccw_orient = b.edgeuse(eu_ccw)?.orientation;
    let mut ext_param = ccw_ivl.min() - curve_extension_factor * ccw_ivl.length();
    if ccw_orient == OrientType::Opposite {
        ext_param = ccw_ivl.max() + curve_extension_factor * ccw_ivl.length();
    }
    let mut ccw_ext = extended_uv_curve(&uv_ccw, ext_param)?;

    let cw_ivl = uv_cw.natural_interval();
    let cw_orient = b.edgeuse(eu_cw)?.orientation;
    ext_param = cw_ivl.max() + curve_extension_factor * cw_ivl.length();
    if cw_orient == OrientType::Opposite {
        ext_param = cw_ivl.min() - curve_extension_factor * cw_ivl.length();
    }
    let mut cw_ext = extended_uv_curve(&uv_cw, ext_param)?;

    // Now we have two extended curves - intersect the surfaces
    let deg20_rad = 20.0 * PI / 360.0;
    let ssi_tol = (b.tolerance() / 4.0).abs();
    let mut inter = ext_surface.global_surface_intersect(
        k,
        &ext_domain,
        &ext_mating,
        &mating_domain,
        [true, true],
        Some(ssi_tol),
        Some(deg20_rad),
    )?;

    // Now see if we have an intersection curve that has two intersections with the
    // extended parameter space curves.
    let mut found = None;
    for i in 0..inter.surface1_uv_curves.len() {
        let int_crv = inter
            .surface1_uv_curves
            .get(i)
            .and_then(Option::as_ref)
            .ok_or(null_deref("null intersection UV curve"))?;
        let Some(sol_ccw) = uv_curve_hit(
            k,
            &ccw_ext,
            int_crv,
            ssi_tol,
            ccw_orient == OrientType::Same,
        )?
        else {
            continue;
        };
        let Some(sol_cw) = uv_curve_hit(
            k,
            &cw_ext,
            int_crv,
            ssi_tol,
            cw_orient == OrientType::Opposite,
        )?
        else {
            continue;
        };
        if i >= inter.curves_3d.len() {
            return Err(null_deref("intersection without 3D curve"));
        }
        let c3d = inter.curves_3d.remove(i);
        let uv = inter
            .surface1_uv_curves
            .remove(i)
            .ok_or(null_deref("null intersection UV curve"))?;
        found = Some((sol_ccw, sol_cw, c3d, into_bspline(uv)?));
        break;
    }

    // If we did not find the solutions we are done with an error
    let Some((sol_ccw, sol_cw, mut found_3d, mut found_uv)) = found else {
        return Err(SolidError::topology(OP, TopologyFailure::NoMatingCurve));
    };

    // Here we found solutions to things - do some trimming and to get the proper
    // length curves.
    let ccw_trim = sol_ccw.start.param(0)?;
    let mut ccw_trim_ivl = ccw_ext.natural_interval();
    // (fork 60a8a51 passes both interval statuses on: `SER`)
    let set = if ccw_orient == OrientType::Same {
        ccw_trim_ivl.set_min_max(ccw_trim, ccw_trim_ivl.max())
    } else {
        ccw_trim_ivl.set_min_max(ccw_trim_ivl.min(), ccw_trim)
    };
    set?;
    // may snap sIvl by tol to existing knots
    match ccw_ext.trim(k, &mut ccw_trim_ivl, TrimMode::Notify) {
        Ok(()) => {}
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Err(_) => return Ok(()),
    }

    let cw_trim = sol_cw.start.param(0)?;
    let mut cw_trim_ivl = cw_ext.natural_interval();
    let set = if cw_orient == OrientType::Same {
        cw_trim_ivl.set_min_max(cw_trim_ivl.min(), cw_trim)
    } else {
        cw_trim_ivl.set_min_max(cw_trim, cw_trim_ivl.max())
    };
    set?;
    match cw_ext.trim(k, &mut cw_trim_ivl, TrimMode::Notify) {
        Ok(()) => {}
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Err(_) => return Ok(()),
    }

    let mut crv_trim_ivl = Extent1d::from_value(sol_ccw.start.param(1)?);
    crv_trim_ivl.add_value(sol_cw.start.param(1)?);

    let new_orient = if sol_ccw.start.param(1)? < sol_cw.start.param(1)? {
        OrientType::Opposite
    } else {
        OrientType::Same
    };

    // may snap sIvl by tol to existing knots
    found_3d.trim(k, &mut crv_trim_ivl, TrimMode::Notify)?;
    found_uv.trim(k, &mut crv_trim_ivl, TrimMode::Notify)?;

    // Compute a UV bounding box for the new UV curves.
    let req = BoundingBoxRequest {
        normal: true,
        pseudo: false,
        polar: false,
    };
    let bbox_of = |c: &BSplineCurve, ivl: &Extent1d| -> Result<Extent3d> {
        c.calculate_bounding_box(ivl, req)?
            .normal
            .ok_or(null_deref("missing box"))
    };
    let mut uv_bbox = Extent3d::new();
    uv_bbox = uv_bbox.union(&bbox_of(&cw_ext, &cw_trim_ivl)?);
    uv_bbox = uv_bbox.union(&bbox_of(&ccw_ext, &ccw_trim_ivl)?);
    uv_bbox = uv_bbox.union(&bbox_of(&found_uv, &crv_trim_ivl)?);

    // Determine if we can use original surface or need to replace it with the
    // extended one.
    let mut uv_domain = Extent2d::from_extent3d(&uv_bbox);
    let replaced = if uv_domain.is_contained_by(&orig_domain, EFF_ZERO) {
        if !uv_domain.is_contained_by(&b.face(face)?.uv_domain, EFF_ZERO) {
            face2::set_uv_domain(b, face, &orig_domain)?;
        }
        Some(ext_surface)
    } else {
        // Need to replace it.
        uv_domain = uv_domain.union(&orig_domain);
        ext_surface.trim_with_domain(k, &mut uv_domain)?;

        // replace pFace's surface (deletes all pFace UVTrimCurves)
        let _ = replace_surface(
            k,
            b,
            env,
            face,
            ext_surface,
            face_ref,
            OldSurface::Delete,
            true,
        )?;
        None
    };

    // Replace Edge->Curve and set its new domain
    // side effect: delete current pLaminaEdgeToModify->UVTrimCurves
    give_edge_curve(b, env, lamina, found_3d)?;
    edge::set_interval(b, lamina, &crv_trim_ivl)?;
    let prim = eu1::primary_edgeuse(b, lamina)?.ok_or(null_deref("edge without edge use"))?;
    let tol = b.edge(lamina)?.tolerance;
    let _ = eu1::set_uv_trim_curve(
        b,
        prim,
        UvTrimCurveArg::New(Box::new(Curve::from(found_uv))),
        tol,
        true,
        None,
    )?;
    edge::set_orientation(b, lamina, new_orient)?;

    // Update the geometry of the Vertices.
    let vu = b
        .edgeuse(prim)?
        .vertexuse
        .ok_or(null_deref("edge use without vertex use"))?;
    let v = b
        .vertexuse(vu)?
        .vertex
        .ok_or(null_deref("vertex use without vertex"))?;
    let pnt = normalized_evaluate_3d(k, b, prim, 0.0)?;
    set_vertex_point(b, env, v, pnt)?;
    let mate = eu1::mate(b, prim)?.ok_or(null_deref("edge use without mate"))?;
    let vu = b
        .edgeuse(mate)?
        .vertexuse
        .ok_or(null_deref("edge use without vertex use"))?;
    let v = b
        .vertexuse(vu)?
        .vertex
        .ok_or(null_deref("vertex use without vertex"))?;
    let pnt = normalized_evaluate_3d(k, b, prim, 1.0)?;
    set_vertex_point(b, env, v, pnt)?;

    // Now see what we need to do with the side curves.
    for (eu_side, side_ivl, side_trim_ivl, side_ext) in [
        (eu_ccw, ccw_ivl, ccw_trim_ivl, ccw_ext),
        (eu_cw, cw_ivl, cw_trim_ivl, cw_ext),
    ] {
        let e_side = b
            .edgeuse(eu_side)?
            .edge
            .ok_or(null_deref("edge use without edge"))?;
        if side_ivl.contains_value(side_trim_ivl.min(), 0.0)
            && side_ivl.contains_value(side_trim_ivl.max(), 0.0)
        {
            // Use existing curves but trim them back.
            edge::set_interval(b, e_side, &side_trim_ivl)?;
            trim_uv_trim_curve(k, b, eu_side, &side_trim_ivl)?;
        } else {
            let tol = b.edge(e_side)?.tolerance / 4.0;
            let face_domain = b.face(face)?.uv_domain;
            let side_curve = Curve::from(side_ext);
            let lifted = if let Some(surface) = replaced.as_ref() {
                surface.lift_curve(
                    k,
                    &face_domain,
                    &side_curve,
                    &side_curve.natural_interval(),
                    tol,
                    true,
                )?
            } else {
                // the face's surface (an exact evaluation copy, as the B-rep is borrowed
                // meanwhile); the lift reads its continuities and makes no cache
                let surface = b
                    .face(face)?
                    .surface
                    .as_ref()
                    .ok_or(null_deref("face without surface"))?
                    .clone_for_evaluation()?;
                surface.lift_curve(
                    k,
                    &face_domain,
                    &side_curve,
                    &side_curve.natural_interval(),
                    tol,
                    true,
                )?
            };
            let new_3d = lifted.curve;
            let new_ivl = new_3d.natural_interval();
            // side effect: delete current UVTrimCurves
            give_edge_curve(b, env, e_side, new_3d)?;
            edge::set_interval(b, e_side, &new_ivl)?;
            let _ = eu1::set_uv_trim_curve(
                b,
                eu_side,
                UvTrimCurveArg::New(Box::new(side_curve)),
                lifted.max_approx_dev,
                true,
                None,
            )?;
        }
    }
    Ok(())
}

/// `SmVertex::SetPoint` through the notification environment.
fn set_vertex_point(b: &mut Brep, env: &mut NotifyEnv<'_>, v: VertexId, p: Point3) -> Result<()> {
    let this = (env.key_of)(EntityRef::Vertex(v));
    let key_of = env.key_of;
    let vu_ref = |vu: VertexuseId| key_of(EntityRef::Vertexuse(vu));
    vertex::set_point(
        b,
        v,
        p,
        &mut *env.records,
        &mut *env.attributes,
        env.context.as_deref_mut(),
        this,
        &vu_ref,
    )
}

/// `pEU->GetOrCreateUVTrimCurve(pUV)` (status ignored upstream, passed on here, WR-658;
/// header defaults `NULL`, `NULL`, `TRUE`), then `SER(pUV->Copy(..))`: a copy of the edge
/// use's UV trim curve. A missing curve is dereferenced upstream (after its `SM_ASSERT`). UV trim curves are
/// made as B-splines (the `SmBSplineCurve*&` overload casts). An `SmLine` is an
/// `SmBSplineCurve`: its copy serves `CreateExtendedCurve` through its B-spline part,
/// whose NURB `GetOrCreateGwNurbPointer` makes (`MakeNurb`, the `SmLine` override; status
/// ignored) when missing. A curve of another kind is [`SolidError::InvalidInput`].
fn uv_trim_curve_copy(k: &Kernel, b: &mut Brep, eu: EdgeuseId) -> Result<BSplineCurve> {
    // (status ignored upstream; fork 60a8a51 passes it on: `SER`)
    eu3::get_or_create_uv_trim_curve(k, b, eu, false, false, true)?.status?;
    let curve = eu1::uv_trim_curve(b, eu)?
        .0
        .ok_or(null_deref("edge use without UV trim curve"))?;
    match curve.kind() {
        CurveKind::BSpline(c) => Ok(c.clone()),
        CurveKind::Line(l) => {
            let mut l = l.clone();
            if l.base.gw_nurb().is_none() {
                let _ = l.make_nurb();
            }
            Ok(l.base)
        }
        _ => Err(SolidError::InvalidInput {
            operation: OP,
            reason: "UV trim curve is not a B-spline",
        }),
    }
}

/// `SER(pEU->GetOrCreateUVTrimCurve(pUV))` then `pUV->Trim(ivl)` (`bNotify` default
/// `TRUE`; status ignored upstream, passed on as the fork does). The curve is the
/// one of the edge use or its mate (the owner of the pair's curve); a missing curve is
/// dereferenced upstream.
fn trim_uv_trim_curve(k: &Kernel, b: &mut Brep, eu: EdgeuseId, ivl: &Extent1d) -> Result<()> {
    eu3::get_or_create_uv_trim_curve(k, b, eu, false, false, true)?.status?;
    let (Some(_), Some(owner)) = eu1::uv_trim_curve(b, eu)? else {
        return Err(null_deref("edge use without UV trim curve"));
    };
    let curve = b
        .edgeuse_mut(owner)?
        .uv_trim_curve
        .as_mut()
        .ok_or(null_deref("edge use without UV trim curve"))?;
    // may snap sIvl by tol to existing knots
    let mut trim_ivl = *ivl;
    // (status ignored upstream; fork 60a8a51 passes the trim's status on: `SER`)
    curve.trim(k, &mut trim_ivl, TrimMode::Notify)?;
    Ok(())
}

/// `SER(pEU->NormalizedEvaluate(t, FALSE, pnt))` (3D; header defaults: no derivative,
/// `bOKToMakeUVTrimCurve = TRUE`).
fn normalized_evaluate_3d(k: &Kernel, b: &mut Brep, eu: EdgeuseId, t: f64) -> Result<Point3> {
    Ok(eu3::normalized_evaluate(k, b, eu, t, false, false, true)?.point)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::surface::plane::Plane;
    use crate::topology::Face;

    fn line(a: Point3, b: Point3) -> Curve {
        Curve::from(BSplineCurve::create_line_segment(3, a, b).unwrap())
    }

    /// A B-rep with one vertex, one edge (a line from the origin to (2, 0, 0)) and one
    /// face on the plane z = 1.
    fn brep() -> (Brep, VertexId, EdgeId, FaceId) {
        let mut b = Brep::new();
        let v = b.add_vertex(Point3::new(1.0, 2.0, 3.0)).unwrap();
        let e = b.add_edge(v, v).unwrap();
        b.edge_mut(e).unwrap().curve =
            Some(line(Point3::new(0.0, 0.0, 0.0), Point3::new(2.0, 0.0, 0.0)));
        let s = b.add_shell().unwrap();
        let f = b.add_face_record(Face::new(s)).unwrap();
        b.face_mut(f).unwrap().surface = Some(Surface::from(Plane::from_normal(
            Point3::new(0.0, 0.0, 1.0),
            Vec3::new(0.0, 0.0, 1.0),
        )));
        (b, v, e, f)
    }

    /// A region key that is no region of the notifying B-rep stays unresolved
    /// (the documented gap of [`BrepRegions`]); a region of the B-rep resolves.
    #[test]
    fn brep_regions_lookup_defers_foreign_key() {
        use crate::topology::loopuse::notify_ref;
        use shell::RegionLookup;
        let (b, _, _, _) = brep();
        let key_of = |e: EntityRef| notify_ref(e);
        let lookup = BrepRegions {
            b: &b,
            key_of: &key_of,
        };
        for (id, _) in b.regions().iter() {
            let k = notify_ref(EntityRef::Region(id)).key;
            assert!(lookup.resolve_region(k).is_ok());
        }
        let foreign = notify_ref(EntityRef::Region(RegionId::from_index(99))).key;
        assert!(matches!(
            lookup.resolve_region(foreign),
            Err(SolidError::Unported {
                unit: "topology.shell",
                ..
            })
        ));
    }

    /// The region keys of a [`RegionNotifyState`] are arena identities: the heal path's
    /// tracker (`entity_of_notify_key`, the inverse of `notify_ref`) decodes a split's
    /// regions back to themselves for every index (a bare index decoded region `r >= 1`
    /// as `Brep(r - 1)`), and rejects the record-less key of any other entity.
    #[test]
    fn region_only_keys_decode_as_the_tracker_reads_them() {
        use crate::topology::loopuse::{entity_of_notify_key, notify_ref};
        use crate::topology::RegionId;
        for i in [0, 1, 2, 7, u32::MAX] {
            let r = EntityRef::Region(RegionId::from_index(i));
            let key = region_only_key(r);
            assert_eq!(key, notify_ref(r));
            assert_eq!(entity_of_notify_key(key.key), Some(r));
        }
        let other = region_only_key(EntityRef::Face(FaceId::from_index(1)));
        assert_eq!(entity_of_notify_key(other.key), None);
        let mut b = Brep::new();
        let r0 = b
            .add_region_record(crate::topology::Region::default())
            .unwrap();
        let r1 = b
            .add_region_record(crate::topology::Region::default())
            .unwrap();
        let state = RegionNotifyState::new(&b);
        for r in [r0, r1] {
            let key = region_only_key(EntityRef::Region(r)).key;
            assert!(state.records.contains_key(&key));
            assert_eq!(entity_of_notify_key(key), Some(EntityRef::Region(r)));
        }
    }

    /// `MakeEdgeTopology` between two shell vertices deletes the end vertex shell
    /// (`delete pEndShell`) and both shell vertex uses (`delete pVU`): the region keeps
    /// one wire shell and the arenas no orphan (the edge's two vertex uses remain).
    /// Mating a lamina edge with editing off is an `SM_ERR` that says so.
    #[test]
    fn mating_without_editing_is_a_typed_failure() {
        let k = Kernel::default();
        let (mut b, _, e, f) = brep();
        let mating = b.face(f).unwrap().surface.clone().unwrap();
        let mut state = ArenaNotifyState::new(&b);
        let mut env = state.env(None);
        let err =
            mate_lamina_edge_to_surface(&k, &mut b, &mut env, e, &mating, 1.0, 1.0).unwrap_err();
        assert_eq!(err.upstream_status(), Some(SM_ERR));
        assert_eq!(err.operation(), OP);
        assert_eq!(
            err.topology_failure(),
            Some(&TopologyFailure::EditingDisabled)
        );
    }

    #[test]
    fn edge_between_shell_vertices_deletes_the_merged_shell() {
        let mut k = Kernel::default();
        let mut b = Brep::new_with_infinite_region().unwrap();
        let (_, v1) = make_shell_vertex_topology(&mut b, None).unwrap();
        let (end_shell, v2) = make_shell_vertex_topology(&mut b, None).unwrap();
        assert_eq!(b.shells().len(), 2);
        let mut state = ArenaNotifyState::new(&b);
        let mut env = state.env(None);
        make_edge_topology(&mut k, &mut b, None, v1, v2, &mut env).unwrap();
        assert_eq!(b.shells().len(), 1);
        assert!(b.shell(end_shell).is_err());
        let region = b.infinite_region().unwrap();
        assert_eq!(b.region(region).unwrap().shells.len(), 1);
        assert_eq!(b.vertexuses().len(), 2);
    }

    fn solution(objects: &[CacheObject], params: &[f64]) -> Solution<CacheObject> {
        let mut s = Solution::new();
        for (i, o) in objects.iter().enumerate() {
            s.objects[i] = Some(*o);
        }
        s.num_objects = objects.len();
        for (i, p) in params.iter().enumerate() {
            s.start.parameters[i] = *p;
        }
        s
    }

    #[test]
    fn point_from_solution_walks_the_parameters() {
        let (b, v, e, f) = brep();
        // edge (1 parameter), face (2), vertex (0), curve (1)
        let objs = [
            CacheObject::Edge(e),
            CacheObject::Face(f),
            CacheObject::Vertex(v),
            CacheObject::Curve(e),
        ];
        let s = solution(&objs, &[0.25, 0.5, 0.75, 1.0]);
        let edge = b.edge(e).unwrap().curve.as_ref().unwrap();
        assert_eq!(
            point_from_solution(&Kernel::default(), &b, &s, 0).unwrap(),
            edge.evaluate_point(&Kernel::default(), 0.25).unwrap()
        );
        let plane = b.face(f).unwrap().surface.as_ref().unwrap();
        assert_eq!(
            point_from_solution(&Kernel::default(), &b, &s, 1).unwrap(),
            plane
                .evaluate_point(&Kernel::default(), Point2::new(0.5, 0.75))
                .unwrap()
        );
        assert_eq!(
            point_from_solution(&Kernel::default(), &b, &s, 2).unwrap(),
            Point3::new(1.0, 2.0, 3.0)
        );
        assert_eq!(
            point_from_solution(&Kernel::default(), &b, &s, 3).unwrap(),
            edge.evaluate_point(&Kernel::default(), 1.0).unwrap()
        );
    }

    #[test]
    fn point_from_solution_odd_objects() {
        let (b, _, _, f) = brep();
        // a surface object is no curve, edge, vertex or face: SE(SM_ERR), the origin
        let s = solution(&[CacheObject::Surface(f)], &[]);
        assert_eq!(
            point_from_solution(&Kernel::default(), &b, &s, 0).unwrap(),
            Point3::new(0.0, 0.0, 0.0)
        );
        // a null object is dereferenced upstream
        let s = solution(&[], &[]);
        assert!(matches!(
            point_from_solution(&Kernel::default(), &b, &s, 0),
            Err(SolidError::InvalidInput { .. })
        ));
    }

    #[test]
    fn check_and_fix_without_edge_uses() {
        let (mut b, ..) = brep();
        let k = Kernel::default();
        check_and_fix_uv_trim_curves(&k, &mut b).unwrap();
    }

    #[test]
    fn notify_without_cache_only_propagates() {
        let (b, _, e, _) = brep();
        let mut records = crate::topology::topology::NotifyRecords::new();
        let mut attrs = AttributeStore::default();
        let key_of = |x: EntityRef| ObjectRef {
            type_code: 0,
            key: ObjectKey(match x {
                EntityRef::Edge(e) => u64::from(e.index()) + 1,
                _ => 0,
            }),
        };
        let mut env = NotifyEnv {
            records: &mut records,
            attributes: &mut attrs,
            context: None,
            key_of: &key_of,
        };
        for op in [
            NotifyOperation::AddToBrep,
            NotifyOperation::RmFromBrep,
            NotifyOperation::PreEdit,
            NotifyOperation::Destruction,
        ] {
            notify(
                &b,
                &mut env,
                None,
                op,
                [Some(NotifyArg::Entity(EntityRef::Edge(e))), None, None],
            )
            .unwrap();
        }
    }

    /// A review case on #26759: a face added to a built cache through the notification
    /// path (`AddToBrep`) with a surface that keeps a procedural definition clears the
    /// surface tree's `surface_boxes_exact`, which the build set for a box of planes; a
    /// plain face added the same way leaves it set.
    #[test]
    fn a_procedural_face_added_to_a_cache_clears_its_exact_surface_boxes() {
        use crate::math::Vec3;
        use crate::nurbs::b_spline_curve::BSplineCurve;
        use crate::nurbs::b_spline_surface::BSplineSurface;
        use crate::primitive::api_primitives::create_box;
        use crate::surface::procedural_sweep::{ProceduralSweep, ScrewMotion};
        use crate::surface::surface::Surface;
        use crate::topology::loopuse::notify_ref;

        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0).unwrap();
        let keys = |o: CacheObject| caller_cache_key(&notify_ref, o);
        let mut cache =
            Some(brep_cache::make_brep_cache(&k, CacheSource::Brep(&b), &keys).unwrap());
        let exact = |c: &Option<BrepCache>| {
            c.as_ref()
                .and_then(BrepCache::surface_tree)
                .unwrap()
                .surface_boxes_exact()
        };
        assert!(exact(&cache), "a box of planes vouches for its boxes");

        let faces = crate::topology::brep::faces(&b, None).unwrap();
        let mut records = crate::topology::topology::NotifyRecords::new();
        let mut attrs = AttributeStore::default();
        let add = |b: &Brep, cache: &mut Option<BrepCache>, records: &mut _, attrs: &mut _, f| {
            let mut env = NotifyEnv {
                records,
                attributes: attrs,
                context: None,
                key_of: &notify_ref,
            };
            let mut slot = BrepCacheSlot { kernel: &k, cache };
            notify(
                b,
                &mut env,
                Some(&mut slot),
                NotifyOperation::AddToBrep,
                [Some(NotifyArg::Entity(EntityRef::Face(f))), None, None],
            )
            .unwrap();
        };
        // a plain face joins: still exact
        add(&b, &mut cache, &mut records, &mut attrs, faces[0]);
        assert!(exact(&cache), "a plane joined");

        // a face whose surface keeps a swept definition joins
        let mut swept = Surface::from(
            BSplineSurface::create_bilinear_surface(
                Vec3::new(0.0, 0.0, 0.0),
                Vec3::new(10.0, 0.0, 0.0),
                Vec3::new(0.0, 10.0, 0.0),
                Vec3::new(10.0, 10.0, 0.0),
            )
            .unwrap(),
        );
        let line = BSplineCurve::create_line_segment(
            3,
            Vec3::new(0.0, 0.0, 0.0),
            Vec3::new(10.0, 0.0, 1.0),
        )
        .unwrap();
        let motion = ScrewMotion::new(Vec3::ZERO, Vec3::Z, 1.5, None).unwrap();
        swept.set_sweep_definition(
            ProceduralSweep::create(&line, motion, &[0.0, 0.5, 1.0], &[0.25, 0.25]).unwrap(),
        );
        b.face_mut(faces[1]).unwrap().surface = Some(swept);
        add(&b, &mut cache, &mut records, &mut attrs, faces[1]);
        assert!(!exact(&cache), "a swept face joined");
    }

    /// The bytes of the upstream test file `name`.
    fn test_file(name: &str) -> Vec<u8> {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../upstream/TestFiles/pt_TestFiles")
            .join(name);
        std::fs::read(path).unwrap()
    }

    /// B-rep file `name` as a read leaves it.
    fn read_brep_file(k: &mut Kernel, name: &str) -> Brep {
        use crate::topology::database_io::FileType;
        use crate::topology::loopuse::notify_ref;
        use crate::topology::topology::NotifyRecords;
        let mut b = Brep::new_with_infinite_region().unwrap();
        let mut records = NotifyRecords::new();
        let mut attributes = AttributeStore::default();
        let mut env = crate::topology::brep::p10::TopologyEnv {
            all_attributes: &[],
            attributes: &mut attributes,
            key_of: &notify_ref,
            records: &mut records,
            next_key: 1 << 50,
        };
        let bytes = test_file(name);
        crate::topology::brep::p7::read_from_file(
            k,
            &mut b,
            bytes,
            FileType::Ascii,
            false,
            &mut env,
        )
        .unwrap();
        b
    }

    /// The B-reps of part file `name` as a read leaves them.
    fn read_part_file(k: &mut Kernel, name: &str) -> Vec<Brep> {
        use crate::topology::database_io::FileType;
        use crate::topology::loopuse::notify_ref;
        use crate::topology::topology::NotifyRecords;
        let mut records = NotifyRecords::new();
        let mut attributes = AttributeStore::default();
        let key_of = |_: usize, e: EntityRef| notify_ref(e);
        let mut env = crate::topology::part_file::PartEnv {
            attributes: &mut attributes,
            key_of: &key_of,
            records: &mut records,
            next_key: 1 << 50,
        };
        crate::topology::part_file::read_part_from_file(
            k,
            test_file(name),
            FileType::Ascii,
            &mut env,
        )
        .unwrap()
        .breps
    }

    /// The bound [`trim_distance_bound`] proves on how far edge use `eu`'s own trim's image
    /// runs from its edge, closed on the distance (`accept` 0), plus the net's own bound;
    /// `None` without a trim, infinite when it is not enclosed.
    ///
    /// [`trim_distance_bound`]: crate::query::curve_surface_gap::polynomial_pieces::trim_distance_bound
    fn proved_distance(k: &Kernel, b: &Brep, eu: EdgeuseId) -> Option<f64> {
        use crate::query::curve_surface_gap::polynomial_pieces::trim_distance_bound;
        let trim = eu1::uv_trim_curve_pointer(b, eu).unwrap()?;
        let e = eu1::edge(b, eu).unwrap().unwrap();
        let f = eu1::face(b, eu).unwrap().unwrap();
        let s = face2::surface(b, f).unwrap().unwrap();
        let c = edge::curve(b, e).unwrap().unwrap();
        let tol = edge::tolerance(b, e).unwrap();
        let i = edge::interval(b, e).unwrap();
        let own = trim.natural_interval();
        let net = s.procedural_definition().map_or(0.0, |d| d.bound());
        Some(match (nurb_form(c).unwrap(), nurb_form(trim).unwrap()) {
            (Some(c), Some(w)) => trim_distance_bound(
                k,
                &c,
                [i.min(), i.max()],
                &w,
                [own.min(), own.max()],
                s,
                tol / 1000.0,
                0.0,
            )
            .unwrap()
            .map_or(f64::INFINITY, |g| g + net),
            _ => f64::INFINITY,
        })
    }

    /// The largest distance, over `n + 1` points of edge use `eu`'s own trim's image, to the
    /// nearest of 4097 points of its edge refined by golden-section search: a check that
    /// can disprove a bound (it is below the true distance up to the search), never prove
    /// one.
    fn sampled_distance(k: &Kernel, b: &Brep, eu: EdgeuseId, n: u32) -> f64 {
        let trim = eu1::uv_trim_curve_pointer(b, eu).unwrap().unwrap();
        let e = eu1::edge(b, eu).unwrap().unwrap();
        let f = eu1::face(b, eu).unwrap().unwrap();
        let s = face2::surface(b, f).unwrap().unwrap();
        let c = edge::curve(b, e).unwrap().unwrap();
        let i = edge::interval(b, e).unwrap();
        let own = trim.natural_interval();
        let at = |t: f64, p: Point3| c.evaluate_point(k, t).unwrap().distance(p);
        let mut worst = 0.0_f64;
        for j in 0..=n {
            let w = trim
                .evaluate_point(k, own.evaluate(f64::from(j) / f64::from(n)))
                .unwrap();
            let p = s.evaluate_point(k, Point2::new(w.x, w.y)).unwrap();
            let grid = 4096;
            let (mut best, mut at_best) = (f64::INFINITY, 0);
            for g in 0..=grid {
                let d = at(i.evaluate(f64::from(g) / f64::from(grid)), p);
                if d < best {
                    (best, at_best) = (d, g);
                }
            }
            let (mut lo, mut hi) = (
                i.evaluate(f64::from(at_best.max(1) - 1) / f64::from(grid)),
                i.evaluate(f64::from((at_best + 1).min(grid)) / f64::from(grid)),
            );
            for _ in 0..80 {
                let m1 = lo + (hi - lo) * 0.381_966;
                let m2 = hi - (hi - lo) * 0.381_966;
                if at(m1, p) < at(m2, p) {
                    hi = m2;
                } else {
                    lo = m1;
                }
            }
            worst = worst.max(best.min(at(0.5 * (lo + hi), p)));
        }
        worst
    }

    /// Every UV trim curve a read keeps lies within its edge's tolerance of the edge, the
    /// tolerance raised where the cover proved a trim farther. `Defeature/LShape_I.smb`'s
    /// trims of edge uses 242 and 246 lie on their edges (4.5e-14 off) with another
    /// parameterisation (1.1e-5 apart at equal parameters, over the tolerance of 1e-5):
    /// their edges keep that tolerance. Each proved bound is checked against a dense sample
    /// of the distance, which could disprove it.
    #[test]
    fn every_kept_trim_is_within_its_edge_tolerance() {
        let mut k = Kernel::default();
        let b = read_brep_file(&mut k, "Defeature/LShape_I.smb");
        let mut kept = 0;
        let mut failures = Vec::new();
        for eu in edgeuses(&b, None).unwrap() {
            let Some(bound) = proved_distance(&k, &b, eu) else {
                continue;
            };
            kept += 1;
            let e = eu1::edge(&b, eu).unwrap().unwrap();
            let tol = edge::tolerance(&b, e).unwrap();
            let sampled = sampled_distance(&k, &b, eu, 64);
            if !(bound <= tol && sampled <= bound) {
                failures.push(format!(
                    "eu {}: bound {bound:e} sampled {sampled:e} tolerance {tol:e}",
                    eu.index()
                ));
            }
        }
        assert!(kept > 0 && failures.is_empty(), "{kept}: {failures:#?}");
        for (eu, e) in [(242, 32), (246, 60)] {
            let eu = EdgeuseId::from_index(eu);
            let e = EdgeId::from_index(e);
            assert_eq!(eu1::edge(&b, eu).unwrap(), Some(e));
            assert_eq!(edge::tolerance(&b, e).unwrap(), 1e-5);
            assert!(sampled_distance(&k, &b, eu, 64) < 1e-12);
        }
    }

    /// `Solids/fillet_ts.smb`: the trim of edge use 58 leaves edge 29 by about 2.63e-5 between
    /// its ends (sampled), above the edge's tolerance in the file (1.86e-5), and the cover
    /// raises the tolerance to the proved distance, which the dense sample stays under. (The
    /// face keeps the file's B-spline surface, an exact copy of its analytic surface (WR-450,
    /// #18923), so the trim is measured on the surface it was written on; when the analytic
    /// surface replaced it, the same trim sat 2.14e-2 off.) Edge 27's
    /// trim lies on its edge with another parameterisation (3.1e-2 apart at equal
    /// parameters): its tolerance stays 1e-5.
    #[test]
    fn a_trim_off_its_edge_raises_the_tolerance_to_its_distance() {
        let mut k = Kernel::default();
        let b = read_brep_file(&mut k, "Solids/fillet_ts.smb");
        let (eu, e) = (EdgeuseId::from_index(58), EdgeId::from_index(29));
        assert_eq!(eu1::edge(&b, eu).unwrap(), Some(e));
        let tol = edge::tolerance(&b, e).unwrap();
        let sampled = sampled_distance(&k, &b, eu, 1024);
        let (before, after) = b.trim_cover_raises().edges[&e];
        assert_eq!(after.to_bits(), tol.to_bits());
        assert!(
            before < sampled && sampled <= tol,
            "{before:e} {sampled:e} {tol:e}"
        );
        assert!(tol <= sampled * 1.01, "{sampled:e} {tol:e}");
        let bound = proved_distance(&k, &b, eu).unwrap();
        assert!(
            sampled <= bound && bound <= tol,
            "{sampled:e} {bound:e} {tol:e}"
        );
        let (eu, e) = (EdgeuseId::from_index(54), EdgeId::from_index(27));
        assert_eq!(eu1::edge(&b, eu).unwrap(), Some(e));
        assert_eq!(edge::tolerance(&b, e).unwrap(), 1e-5);
        assert!(sampled_distance(&k, &b, eu, 256) < 1e-12);
    }

    /// `ss_plane_sph1.smp`'s sheet on the sphere about (10, 2, 2) of radius 2: a part file's
    /// read covers its kept trims as a B-rep file's does. Every kept trim is within its
    /// edge's tolerance ([`proved_distance`], checked by a dense sample).
    ///
    /// The face's area, enclosed, is then that of the region the edges' own 3D curves bound,
    /// `EDGES_AREA`, up to a strip along the loop as wide as the widest tolerance (with the
    /// curves' 1e-7 off the sphere added). The loop is no longer than `8 pi`: the cut circle
    /// on the sphere of radius 2 (at most a great circle, `4 pi`) and the seam, a meridian
    /// (at most `2 pi`), traversed twice.
    ///
    /// `EDGES_AREA` (25.144566844852648) was computed outside the kernel (review r1 of
    /// tangency-labs/solidcraft#19295): each edge's 3D curve (within 1e-7 of the sphere about
    /// (10, 2, 2) of radius 2) projected radially onto the sphere, and the region the
    /// projected loop bounds integrated by quadrature in the sphere's angles.
    #[test]
    fn the_plane_sphere_sheet_area_is_bounded_by_its_edges() {
        const EDGES_AREA: f64 = 25.144566844852648;
        let mut k = Kernel::default();
        let mut breps = read_part_file(&mut k, "ss_plane_sph1.smp");
        let b = breps.first_mut().unwrap();
        // (the sheet's sphere keeps the file's NURB, so its kept trims are the file's on
        // their own surface: each is within its edge's tolerance as read, proved below, and
        // the cover raises nothing)
        assert!(b.trim_cover_raises().edges.is_empty());
        let mut widest = 0.0_f64;
        let (mut failures, mut kept) = (Vec::new(), 0);
        for eu in edgeuses(b, None).unwrap() {
            let Some(bound) = proved_distance(&k, b, eu) else {
                continue;
            };
            kept += 1;
            let e = eu1::edge(b, eu).unwrap().unwrap();
            let tol = edge::tolerance(b, e).unwrap();
            let sampled = sampled_distance(&k, b, eu, 256);
            if !(bound <= tol && sampled <= bound) {
                failures.push(format!("eu {}: {bound:e} {sampled:e} {tol:e}", eu.index()));
            }
        }
        // (the sheet's eight edges each have one trimmed use: four B-spline trims, four lines)
        assert!(kept == 8 && failures.is_empty(), "{kept}: {failures:#?}");
        for (e, _) in b.edges().iter() {
            widest = widest.max(edge::tolerance(b, e).unwrap());
        }
        let faces: Vec<FaceId> = b.faces().iter().map(|(f, _)| f).collect();
        let area = crate::mass::enclosure::enclose_face_area_relative(&k, b, &faces, 1e-9).unwrap();
        let strip = 8.0 * PI * (widest + 1e-7);
        assert!(
            area.lo - strip <= EDGES_AREA && EDGES_AREA <= area.hi + strip,
            "[{}, {}] strip {strip:e}",
            area.lo,
            area.hi
        );
    }

    /// `Fillet/corner_box.smb` edge 13: the healer raised it to cover its edge/face gap,
    /// and the kept-trim cover raises it again (its trims run 3.2e-5 from it, sampled),
    /// recording the healer's value. The tolerance geometry is fitted at along the edge is
    /// the one the healer's tolerance gives, so the cover's raise does not loosen a fit;
    /// once the edge's tolerance moves off the raised value, the record no longer applies.
    #[test]
    fn a_cover_raise_does_not_loosen_the_fit() {
        use crate::topology::edgeuse::p3::fit_tolerance;
        let mut k = Kernel::default();
        let mut b = read_brep_file(&mut k, "Fillet/corner_box.smb");
        let e = p1::edges(&b, None).unwrap()[13];
        let raises = b.trim_cover_raises();
        let &(before, after) = raises.edges.get(&e).unwrap_or_else(|| panic!("{raises:?}"));
        assert_eq!(edge::tolerance(&b, e).unwrap(), after);
        assert!(before > 1.7e-5 && after > 3e-5, "{before:e} {after:e}");
        let sampled = edgeuses(&b, None)
            .unwrap()
            .into_iter()
            .filter(|&eu| eu1::edge(&b, eu).unwrap() == Some(e))
            .filter(|&eu| eu1::uv_trim_curve_pointer(&b, eu).unwrap().is_some())
            .map(|eu| sampled_distance(&k, &b, eu, 1024))
            .fold(0.0, f64::max);
        assert!(sampled > before && sampled <= after, "{sampled:e}");
        let fit = fit_tolerance(&k, &mut b, e).unwrap();
        // a copy carries the record, and fits along the copied edge as the source does
        let mut records = crate::topology::topology::NotifyRecords::new();
        let mut attrs = AttributeStore::default();
        let key_of = crate::topology::loopuse::notify_ref;
        let mut env = NotifyEnv {
            records: &mut records,
            attributes: &mut attrs,
            context: None,
            key_of: &key_of,
        };
        let mut copy =
            crate::topology::brep::p3::api_brep_copy(&mut k, &mut env, Some(&b), &key_of).unwrap();
        assert_eq!(
            copy.trim_cover_raises().edges.len(),
            b.trim_cover_raises().edges.len()
        );
        assert_eq!(
            copy.trim_cover_raises().vertices.len(),
            b.trim_cover_raises().vertices.len()
        );
        let copied: Vec<EdgeId> = copy
            .trim_cover_raises()
            .edges
            .iter()
            .filter(|(_, &r)| r == (before, after))
            .map(|(&c, _)| c)
            .collect();
        assert_eq!(copied.len(), 1, "{:?}", copy.trim_cover_raises());
        assert_eq!(fit_tolerance(&k, &mut copy, copied[0]).unwrap(), fit);
        b.edge_mut(e).unwrap().tolerance = before;
        assert_eq!(fit, fit_tolerance(&k, &mut b, e).unwrap());
        assert!(fit < before);
        b.edge_mut(e).unwrap().tolerance = after * 2.0;
        assert_eq!(fit_tolerance(&k, &mut b, e).unwrap(), after * 2.0);
    }

    /// A cancelled kernel stops the cover with the cancelled status, and it raises no
    /// tolerance: `Solids/fillet_ts.smb`'s edge 29, which the cover raises on a read, keeps
    /// its tolerance from the file.
    #[test]
    fn a_cancelled_cover_raises_nothing() {
        let mut k = Kernel::default();
        let mut b = read_brep_file(&mut k, "Solids/fillet_ts.smb");
        let e = EdgeId::from_index(29);
        let &(before, after) = b.trim_cover_raises().edges.get(&e).unwrap();
        assert!(after > before, "{before:e} {after:e}");
        b.edge_mut(e).unwrap().tolerance = before;
        let tolerances = |b: &Brep| -> Vec<u64> {
            let edges = p1::edges(b, None).unwrap().into_iter();
            let edges = edges.map(|e| edge::tolerance(b, e).unwrap().to_bits());
            let vertices = b.vertices().iter().map(|(_, r)| r.tolerance.to_bits());
            edges.chain(vertices).collect()
        };
        let held = tolerances(&b);
        let token = crate::kernel::CancelToken::default();
        token.cancel();
        let cancelled = Kernel {
            cancel: Some(token),
            ..Kernel::default()
        };
        let stopped = cover_kept_uv_trim_curves(&cancelled, &mut b, true);
        assert!(
            matches!(&stopped, Err(err) if err.is_cancelled()),
            "{stopped:?}"
        );
        assert_eq!(tolerances(&b), held);
        // (not cancelled, the same cover raises the edge again)
        cover_kept_uv_trim_curves(&k, &mut b, true).unwrap();
        assert_eq!(edge::tolerance(&b, e).unwrap(), after);
    }

    /// Regression for #30533: removing a raised edge or vertex drops its entry from
    /// `Brep::trim_cover_raises` so copying and writing the edited B-rep never look up a
    /// deleted id, while still preserving raises on remaining live entities.
    #[test]
    fn removing_a_raised_edge_or_vertex_drops_its_trim_cover_raise() {
        let mut k = Kernel::default();
        let mut b = read_brep_file(&mut k, "Solids/fillet_ts.smb");
        let e = EdgeId::from_index(29);
        assert!(b.trim_cover_raises().edges.contains_key(&e));
        let v = b.trim_cover_raises().vertices.keys().next().copied();

        b.remove_edge_record(e).unwrap();
        assert!(!b.trim_cover_raises().edges.contains_key(&e));
        if let Some(v) = v {
            b.remove_vertex_record(v).unwrap();
            assert!(!b.trim_cover_raises().vertices.contains_key(&v));
        }

        // `set_trim_cover_raises` also filters out non-live ids.
        let mut with_dead = b.trim_cover_raises().clone();
        with_dead.edges.insert(e, (1e-6, 1e-4));
        if let Some(v) = v {
            with_dead.vertices.insert(v, (1e-6, 1e-4));
        }
        b.set_trim_cover_raises(with_dead);
        assert!(!b.trim_cover_raises().edges.contains_key(&e));
        if let Some(v) = v {
            assert!(!b.trim_cover_raises().vertices.contains_key(&v));
        }
    }

    // ---- an edit's attributes handed back in one pass (#28867) --------------------

    /// An edit's naming of a box's attributed objects, then their return, as before
    /// (the set of named keys, the B-rep's listed objects as a set: one search per
    /// object), and with no search: the same store, through an edit that unlinks a face,
    /// deletes a listed edge and a vertex, and attributes a key of no object.
    #[test]
    fn an_edit_hands_its_attributes_back_as_before_without_a_search() {
        use crate::geom::attribute::{Attribute, Behavior, LISTS_SEARCHED};
        use crate::topology::brep::p3::{topology_entity, topology_ref};
        use crate::topology::loopuse::{entity_of_notify_key, notify_ref};
        use std::collections::BTreeSet;
        // (the same box built twice, by the same constructor: one for each way)
        let build = || {
            let mut k = Kernel::default();
            let mut b =
                crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 1.0, 2.0, 3.0)
                    .unwrap();
            for (i, &e) in brep_entities(&b).iter().skip(1).enumerate() {
                let behavior = [Behavior::Copy, Behavior::StandaloneCopy][i % 2];
                b.add_attribute(e, Attribute::long(500, i as i64, behavior))
                    .unwrap();
            }
            b
        };
        let b = build();
        let objects = brep_entities(&b);
        let (face, edge, vertex) = (b.face_list()[0], b.edge_list()[1], b.vertex_list()[2]);
        let edit = |b: &mut Brep, store: &mut AttributeStore| {
            b.retain_face_list(&BTreeSet::from([face]));
            b.remove_edge_record_unlisted(edge).unwrap();
            b.remove_vertex_record(vertex).unwrap();
            let h = store
                .insert(Attribute::long(501, 0, Behavior::Copy))
                .unwrap();
            store.add_attribute(ObjectKey(5), h).unwrap();
        };
        let key_of = |e: EntityRef| topology_ref(3, e);
        let decode = |key: ObjectKey| topology_entity(3, key);

        let mut old = build();
        assert_eq!(old.attribute_store(), b.attribute_store());
        assert_eq!(brep_entities(&old), objects);
        let source = old.take_attributes();
        let mut named = BTreeSet::new();
        let keys = source.attributed_objects();
        assert!(keys
            .iter()
            .filter_map(|&key| entity_of_notify_key(key))
            .all(|e| named.insert(key_of(e).key)));
        let mut store = AttributeStore::default();
        store
            .absorb(source, &|key| {
                Ok(key_of(entity_of_notify_key(key).unwrap()).key)
            })
            .unwrap();
        edit(&mut old, &mut store);
        let listed = old.listed_entities();
        store
            .retain_rekeyed(&|key| {
                decode(key)
                    .filter(|&e| old.still_has(&listed, e))
                    .map(|e| notify_ref(e).key)
            })
            .unwrap();
        old.set_attributes(store);

        let mut new = build();
        assert_eq!(brep_entities(&new), objects);
        LISTS_SEARCHED.with(|n| n.set(0));
        let mut store = AttributeStore::default();
        seed_brep_attributes(&mut store, new.take_attributes(), &key_of).unwrap();
        edit(&mut new, &mut store);
        restore_decoded_attributes(&mut new, store, &decode).unwrap();
        assert_eq!(new.attribute_store(), old.attribute_store());
        assert_eq!(
            LISTS_SEARCHED.with(std::cell::Cell::get),
            0,
            "{} lists",
            keys.len()
        );
        assert_eq!(
            new.attribute_store().attributed_objects().len(),
            keys.len() - 3
        );

        // the flags answer as the set, for every object and for indices past the arenas
        let flags = ListedFlags::of(&old);
        let past = [
            EntityRef::Face(FaceId::from_index(99)),
            EntityRef::Edge(EdgeId::from_index(99)),
            EntityRef::Vertex(VertexId::from_index(99)),
        ];
        for e in objects.into_iter().chain(past) {
            assert_eq!(flags.still_has(&old, e), old.still_has(&listed, e), "{e:?}");
        }
    }

    /// A naming that gives two attributed objects one key is still refused, whatever
    /// the order of its keys.
    #[test]
    fn a_naming_that_repeats_a_key_is_still_refused() {
        use crate::geom::attribute::{Attribute, Behavior};
        let keys = |k: [u64; 3]| k.map(ObjectKey).to_vec();
        assert!(!has_repeated_key(keys([1, 4, 9])));
        assert!(!has_repeated_key(keys([9, 1, 4])));
        assert!(has_repeated_key(keys([9, 1, 9])));
        let (mut b, v, e, f) = brep();
        for x in [EntityRef::Vertex(v), EntityRef::Edge(e), EntityRef::Face(f)] {
            b.add_attribute(x, Attribute::long(500, 1, Behavior::Copy))
                .unwrap();
        }
        // (arena indices alone: the face, the edge and the vertex of index 0 share a key)
        let by_index = |e: EntityRef| ObjectRef {
            type_code: 0,
            key: ObjectKey(crate::topology::loopuse::notify_ref(e).key.0 & 0xffff_ffff),
        };
        let mut store = AttributeStore::default();
        assert_eq!(
            seed_brep_attributes(&mut store, b.take_attributes(), &by_index),
            Err(shared_attribute_key(
                "topology::brep::p2::seed_brep_attributes"
            ))
        );
    }

    /// A grazing ray that crosses a planar face's plane just outside its domain (within
    /// `ray_tol + face_tol`, so `Plane::line_crossing` clamps its UV onto the boundary edge)
    /// must classify by that boundary edge's sectors rather than the single face's material side
    /// (tangency-labs/solidcraft#43478).
    #[test]
    fn a_grazing_ray_clamped_onto_a_face_boundary_classifies_by_that_edge() {
        let mut k = Kernel::default();
        let mut b =
            crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 10.0, 10.0, 10.0)
                .unwrap();
        let outside = b.infinite_region();
        assert!(outside.is_some());
        b.set_tolerance(5e-3);
        let tol = b.tolerance();
        for f in b.face_list().to_vec() {
            face3::set_tolerance(&mut b, f, 5e-3, true, true).unwrap();
        }
        let query = qbrep::BrepQuery::of_brep(&b);
        let start = Point3::new(9.95, 5.0, 12.0);
        let ray = (Point3::new(10.0, 5.0, 10.008) - start).unitize().unwrap();
        let hit = query
            .ray_fire_live(&k, &mut b, start, ray, tol, None)
            .unwrap();
        assert_eq!(hit.region, outside);
        assert_eq!(hit.intersection.point_class(), PointClassType::Edge);

        let control = query
            .ray_fire_live(&k, &mut b, Point3::new(5.0, 5.0, 15.0), -Vec3::Z, tol, None)
            .unwrap();
        assert_eq!(control.region, outside);
        assert_eq!(control.intersection.point_class(), PointClassType::Face);
    }
}
