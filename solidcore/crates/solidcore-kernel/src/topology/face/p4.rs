//! `SmFace`, part 4: the upward-use getters (B-rep, edges, vertices, loop uses, vertex
//! uses, edge uses of the primary face use), the connection test, the line/face
//! intersection, the vertex sector a curve leaves into, and the seam check of faces on
//! periodic surfaces.
//!
//! Upstream: `source/SMLib/src/SmFace.cpp`, `source/SMLib/inc/SmFace.h`.
//!
//! | Rust                                         | Upstream                                     |
//! |----------------------------------------------|----------------------------------------------|
//! | [`brep`]                                     | `SmFace::GetBrep`                            |
//! | [`edges`]                                    | `SmFace::GetEdges`                           |
//! | [`vertices`]                                 | `SmFace::GetVertices`                        |
//! | [`upward_loopuses`]                          | `SmFace::GetUpwardLoopuses`                  |
//! | [`has_loopuses`]                             | (solidcore) `GetUpwardLoopuses` not empty    |
//! | [`upward_vertexuses`]                        | `SmFace::GetUpwardVertexuses`                |
//! | [`upward_edgeuses`]                          | `SmFace::GetUpwardEdgeuses`                  |
//! | [`is_connected_to`]                          | `SmFace::IsConnectedTo`                      |
//! | [`global_line_intersect`], [`global_line_intersect_held`] | `SmFace::GlobalLineIntersect`  |
//! | [`find_vertex_sector`], [`VertexSector`], [`FindVertexSectorArgs`] | `SmFace::FindVertexSector` |
//! | [`has_seam_problem`], [`SeamCheck`], [`HasSeamProblemOptions`] | `SmFace::HasSeamProblem`  |
//! | [`BrepSeamObjects`], `merge_seam_intervals` (crate) | the `SmObject`s of `HasSeamProblem` / `SplitAtSeam`'s `MergeIntervals` |
//! | [`ClassifyProblem`]                          | `SmClassifyProblem` (`SmCurveClass.h`)       |
//! | [`assert_test_face37`]                       | `sm_AssertTestFace37` (file static)          |
//! | `loop_sample_uv_point` (private)             | `sm_GetLoopSampleUVPoint` (file static)      |
//!
//! Deviations:
//! - **Object model.** As [`super::p1`]: free functions over the [`Brep`]'s arenas,
//!   out-parameters are return values. Where upstream dereferences null (a loop use
//!   without face use in `IsConnectedTo`, a face without face uses or a face use
//!   without shell for a shell or region target, a face without surface, an edge use
//!   without edge or CW neighbour) the port returns [`SolidError::InvalidInput`].
//! - **Null entries.** Upstream's getters append whatever the loop uses hold, null
//!   pointers included. A null edge, vertex, vertex use (of an edge use) or face use
//!   face is [`SolidError::InvalidInput`] here, so the outputs hold ids only.
//! - **Attribute filters** (`pOptAttributeId`) are a predicate over the entity, as in
//!   [`crate::topology::loopuse`].
//! - **`GetBrep`** returns the arena B-rep when the face's upward face use reaches a
//!   region on the B-rep's region list, as [`crate::topology::shell::shell_brep`].
//! - **`GlobalLineIntersect`.** The surface's solutions are those of
//!   [`Surface::global_line_intersect`] with the caller's `surface` handle as object
//!   (upstream's surface pointer); [`global_line_intersect_held`] keeps the surface's
//!   cache in the caller's [`HeldSolveCache`] across calls, as upstream keeps it on the
//!   surface. [`global_line_intersect`] builds the surface's cache with the face
//!   ([`crate::query::face::p2::face_surface_cache`], `GetFace()` of the trimmed
//!   cache) when the solve fetches it, so the solve runs on the face's trimmed tree;
//!   the trimmed cache names the surface `EntityRef::Face(f)` (upstream's
//!   `m_cpSurface`, which every node's `mBA_pSurface` becomes after the build; the
//!   leaf solves compute their polar boxes on it). The solve gets the cache with
//!   every handle naming `surface` ([`SurfaceCache::map_handles`]: the line solve
//!   reads only node classes, boxes and the cache surface), its `sm_IsPointValid`
//!   runs the trimmed cache's `PointTest` (a face classification,
//!   [`TrimSrfCache::point_test_in`]), its coincidence check's point solve (a line that may
//!   lie on the surface) runs the fast drop's trim test on the face
//!   (`live_face_fast_drop_test`; upstream's surface reaches its face through `GetFace`),
//!   and `SmFace::PointClassify` of the single values gets the trimmed cache
//!   itself (upstream finds it on the surface). The held variant and
//!   `sm_FaceClassifyUVLine` classify without it. `SmFace::PointClassify` gets the face's tolerance
//!   options as `query.face_p2`'s callers pass them; its status is ignored as
//!   upstream ignores it ([`SolidError::Unported`], `InvalidInput` and `NotFound`
//!   propagate). A range whose `sm_FaceClassifyUVLine` returns no interval reads
//!   `sCC[0]` of an empty array upstream (UB-180); the port
//!   returns `InvalidInput`.
//! - **Zone tolerances.** `GlobalLineIntersect` and `FindVertexSector` take an
//!   `SmZoneTol3d` by value; the `f64` here is converted as that constructor does
//!   ([`tol::zone_tol3d`]: `fabs`, [`tol::USE_DEFAULT`] -> the system zone tolerance).
//! - **`FindVertexSector`'s interval** starts as the curve's natural interval and takes
//!   the orientation's ends through `SetMinMax`, whose failure on a reversed pair is
//!   ignored as upstream (the natural interval stays).
//! - **`FindVertexSector` of a 2D curve** lifts it onto an evaluation snapshot of the
//!   face's concrete surface as a [`CrvOnSurf`] (upstream's `SetAll` takes any
//!   `SmSurface`). The shim passes the edge's 3D curve, so the UV lift is covered by
//!   a Rust regression rather than the native corpus.
//! - **`FindVertexSector`** returns [`VertexSector`]. The out-of-scope `sSurfDomain` of
//!   the 3D branch is reproduced: it is the natural UV domain only on the pass that first
//!   fetches the poles, and an empty extent on later passes, as upstream (a block-local
//!   `SmExtent2d` declared in the loop; WR-177). The seam curves of the closure checks are built
//!   once and dropped at the end (`SmObjDelete`). Statuses upstream ignores
//!   (`NormalizedEvaluate` of the CW neighbour, `DropPoint`, the curve `Evaluate`) are
//!   ignored, keeping [`SolidError::Unported`]; a failed `SER` returns its error.
//! - **`HasSeamProblem`** returns [`SeamCheck`]. Its stage-2 face properties branch
//!   returns `SM_SUCCESS` (`1000`) as its `SmBoolean`, so `has_problem` is `true` there
//!   whatever the properties found, as upstream (WR-176). A seam curve
//!   `CreateSeamCurve` does not make is [`SolidError::InvalidInput`] before any use,
//!   where upstream classifies the NULL curve (UB-253, #519); its periodicity flags are
//!   `bool`, so the port always builds the seam, as upstream does for `TRUE`.
//! - **Face tolerance.** `SmTol::GetZoneTol3d` of a face-owned surface is the face's
//!   `GetTolerance`, which the surface layer cannot reach (`topology.face_p2` stubs
//!   there). `FindVertexSector` passes the face's tolerance explicitly to `IsOnSeam`
//!   and to the pole search of `GetSingularities` / `IsSingularity`; the surface calls
//!   without such an argument (`IsClosed`, `IsPeriodic`, the line intersection) still
//!   return [`SolidError::Unported`] for a face-owned surface.
//! - **Seam curves.** Upstream's seam classifications own their seam curves. Here
//!   the U seam and its UV curve are the caller's temporaries 0 and 1, the V seam's 2
//!   and 3, and [`SeamCheck`] returns the curves (`seam_u`, `seam_v`). The copies
//!   `SetProps_Stage2` keeps in the face properties hold the handles only: a later
//!   caller that resolves their curves needs the curves of the `SeamCheck`.
//!   `SplitAtSeam`'s merges (`merge_seam_intervals`) rebuild them from the face's
//!   surface as this function builds them. Not upstream (tangency-labs/solidcraft#11574):
//!   a native cone's seam meets the face's edges as its ruling ([`Surface::seam_ruling`],
//!   the seam parameter for parameter), which the classification intersects in the seam's
//!   place ([`ClassGeometry::intersect_curve`]); everything else reads the seam itself.
//! - **[`BrepSeamObjects`] as merge objects.** Over `&mut Brep`
//!   ([`BrepSeamObjects::for_merge`]) they are the [`MergeIntervalBrep`] of
//!   `SplitAtSeam`'s `MergeIntervals`: its edits notify into the objects' own empty
//!   records under [`crate::topology::loopuse`]'s identities (a split edge's new curve
//!   in a kind of its own), and a vertex/face gap is the vertex use's cached one,
//!   since the merge holds the kernel mutably.
//! - **`HasSeamProblem` and `SetProps_Stage2`** call each other upstream. Without stage 2
//!   face properties the port runs [`FaceProps::set_props_stage2_with`] with this
//!   function (and the caller's classification objects) as its seam call, passing the
//!   properties' closed flags (an `UNSURE` flag reads as `TRUE`) and the properties
//!   themselves, as `SetProps_Stage2` does. The seam curves are temporaries of the
//!   caller's handle type ([`ClassObject::temporary`]).
//!   Mutable healer callers carry explicit query state through both directions and
//!   retain the vertex/face and edge/face gap-cache updates, including error paths.
//! - **`sm_FaceClassifyUVLine` and `SmFace::SectorClassifyCurveOn`** call
//!   `query::face::p3`; the UV line's classification handles are `topology::face::p2`'s.
//! - **`ClassifyProblem`** is the co-port of `query.face_p1` (re-exported).
//! - **`GetLoopCrossings`** (`intersect.curve_class_p4`) returns its touch lists, which
//!   `HasSeamProblem` stores in the face properties' U or V lists; its status is ignored
//!   as upstream (an ignored error leaves both lists empty, as its own initialisation
//!   does). Not upstream (tangency-labs/solidcraft#11574): it runs only when something
//!   reads the lists. Properties `HasSeamProblem` makes for itself and drops
//!   (`FaceProps::touch_lists_read` false) are read only by its doubly periodic cases, so
//!   on a surface periodic in one direction the classification leaves them empty. The
//!   lists change no classification and no seam verdict there. With
//!   `Kernel::memoize_curve_caches` off they are collected anyway.

use crate::curve::crv_on_surf::CrvOnSurf;
use crate::curve::curve::Curve;
use crate::error::{EntityRef, Result, SolidError};
use crate::geom::attribute::{AttributeStore, ObjectKey};
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::geom_utility::p2::ContinuityType;
use crate::geom::global_solver::SolverOperation;
use crate::geom::object::ObjectRef;
use crate::geom::solution_array::{SolutionArray, SolutionObject, SolutionType};
use crate::geom::tol::{self, skin_reach_3d, SmallTopoType};
use crate::geom::vector2d::Point2;
use crate::heal::face_props::{FaceProps, HealerOpType, LoopObject, PropStage, Tri};
use crate::intersect::curve_class::p1::{CrvDirOnFaceType, CurveClassification, CurveInterval};
use crate::intersect::curve_class::p5::{ClassGeometryMut, MergedTopology, PartialMergeError};
use crate::intersect::curve_class::p6::{MergeContext, MergeIntervalBrep};
use crate::intersect::point_class::{
    ClassGeometry, ClassObject, ClassObjectKind, PointClassType, PointClassification,
};
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3};
use crate::math::{BIG_DOUBLE, EFF_ZERO, EFF_ZERO_SQRT};
use crate::nurbs::b_spline_surface::p1::SurfParamType;
use crate::nurbs::b_spline_surface_n_lib::p2::{EvaluateFlags, OrientType};
use crate::nurbs::knots::Side;
use crate::profile::profile_scope;
use crate::query::face::p2::{
    curve_on_classify_mut, face_cache_tree, face_surface_cache, point_classify, BrepCacheFace,
    CurveOnClassifyBrep, CurveOnClassifyCache, CurveOnClassifyObjects, FaceBrep, FaceSurfaceCache,
    PointClassifyOptions, SnapshotObjects,
};
use crate::surface::surface::p5::{within_a_pole, SS_NONE, SS_UMAX, SS_UMIN, SS_VMAX, SS_VMIN};
use crate::surface::surface::p8::{FaceSolveCache, HeldSolveCache};
use crate::surface::surface::Surface;
use crate::surface::surface_cache::SurfaceCache;
use crate::surface::trim_srf_cache::TrimSrfCache;
use crate::surface::volume::Volume;
use crate::topology::brep::p1::HealLoopHandle;
use crate::topology::edge;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::edgeuse::p3::{self as eu3, BinormalOptions};
use crate::topology::face::p1::SeamProblem;
use crate::topology::face::p2::{
    face_side_regions, review_start_and_stop_on_seam_crv_classifies, UvLineHandle, UvLineObjects,
};
use crate::topology::loopuse::{self, AttributeFilter};
use crate::topology::vertex;
use crate::topology::vertexuse;
use std::collections::BTreeSet;

use crate::topology::{
    Brep, EdgeId, EdgeuseId, FaceId, LoopId, LoopuseId, LoopuseStart, VertexId, VertexuseId,
};

const OP: &str = "topology::face::p4";

fn null(reason: &'static str) -> SolidError {
    SolidError::invalid_input(OP, reason)
}

/// Whether an error is one upstream's ignored status cannot hide: an unported callee, or
/// the port's report of a null dereference or dangling id.
const fn must_propagate(e: &SolidError) -> bool {
    matches!(
        e,
        SolidError::Unported { .. }
            | SolidError::Cancelled { .. }
            | SolidError::OutOfFuel { .. }
            | SolidError::InvalidInput { .. }
            | SolidError::PortInvariant { .. }
            | SolidError::NotFound { .. }
    )
}

// ---- upward-use getters ----------------------------------------------------------------

/// `GetBrep`: the B-rep of the face's upward face use's shell, `None` while the face has
/// no face use (during construction or destruction) or its shell no B-rep.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id; [`SolidError::InvalidInput`] for a face
/// use without shell (an assert upstream, then `NULL`: reported instead).
pub fn brep(b: &Brep, f: FaceId) -> Result<Option<&Brep>> {
    let Some(fu) = b.face(f)?.faceuse else {
        // Can be null during destruction or during construction before being connected
        return Ok(None);
    };
    let Some(sh) = b.faceuse(fu)?.shell else {
        return Ok(None);
    };
    crate::topology::shell::shell_brep(b, sh)
}

/// The loop uses of the upward face use selected as [`eu1::faceuse_loopuses`] selects
/// them; none without face use.
fn selected_loopuses(
    b: &Brep,
    f: FaceId,
    tgt_loops_only: bool,
    tgt_loops: Option<&[LoopId]>,
) -> Result<Vec<LoopuseId>> {
    match b.face(f)?.faceuse {
        Some(fu) => eu1::faceuse_loopuses(b, fu, tgt_loops_only, tgt_loops),
        None => Ok(Vec::new()),
    }
}

/// Visits the loop uses of the upward face use selected as [`eu1::faceuse_loopuses`]
/// selects them without cloning `fu.loopuses` in the common all-loops / outer-loop cases.
fn for_each_selected_loopuse(
    b: &Brep,
    f: FaceId,
    tgt_loops_only: bool,
    tgt_loops: Option<&[LoopId]>,
    mut visit: impl FnMut(LoopuseId) -> Result<()>,
) -> Result<()> {
    let Some(fu) = b.face(f)?.faceuse else {
        return Ok(());
    };
    if !tgt_loops_only {
        for &lu in &b.faceuse(fu)?.loopuses {
            visit(lu)?;
        }
        return Ok(());
    }
    match tgt_loops {
        Some(l) if !l.is_empty() => {
            for lu in eu1::faceuse_loopuses(b, fu, true, Some(l))? {
                visit(lu)?;
            }
            Ok(())
        }
        _ => {
            if let Some(&first) = b.faceuse(fu)?.loopuses.first() {
                visit(first)?;
            }
            Ok(())
        }
    }
}

/// Appends the distinct edges of `lu` in CCW order directly into `out` without per-loop
/// `Vec` / `BTreeSet` allocations on valid loops of at most 16 edges; falls back to
/// [`loopuse::edges`] on a null edge so error precedence matches upstream exactly.
pub(crate) fn append_loopuse_edges(
    b: &Brep,
    lu: LoopuseId,
    attribute: Option<AttributeFilter<'_>>,
    out: &mut Vec<EdgeId>,
    seen_overflow: &mut BTreeSet<EdgeId>,
) -> Result<()> {
    if attribute.is_some() {
        for e in loopuse::edges(b, lu, attribute)? {
            out.push(e.ok_or_else(|| null("GetEdges: edge use without edge"))?);
        }
        return Ok(());
    }
    let LoopuseStart::Edgeuse(Some(start)) = b.loopuse(lu)?.start else {
        return Ok(());
    };
    let loop_start = out.len();
    let max_steps = b.edgeuses().len();
    let mut steps = 0usize;
    let mut eu = Some(start);
    let mut use_set = false;
    while let Some(cur) = eu {
        if steps > max_steps {
            return Err(SolidError::invalid_input(
                "topology::loopuse",
                "loop use CCW chain does not close",
            ));
        }
        steps += 1;
        let rec = b.edgeuse(cur)?;
        let Some(e) = rec.edge else {
            out.truncate(loop_start);
            for e in loopuse::edges(b, lu, None)? {
                out.push(e.ok_or_else(|| null("GetEdges: edge use without edge"))?);
            }
            return Ok(());
        };
        let is_new = if use_set {
            seen_overflow.insert(e)
        } else {
            let slice = out.get(loop_start..).unwrap_or_default();
            if slice.contains(&e) {
                false
            } else {
                if slice.len() >= 16 {
                    seen_overflow.clear();
                    seen_overflow.extend(slice.iter().copied());
                    seen_overflow.insert(e);
                    use_set = true;
                }
                true
            }
        };
        if is_new {
            out.push(e);
        }
        eu = rec.ccw;
        if eu == Some(start) {
            break;
        }
    }
    Ok(())
}

/// Appends the distinct vertices of `lu` in CCW order directly into `out` without per-loop
/// `Vec` / `BTreeSet` allocations on valid loops of at most 16 vertices; falls back to
/// [`loopuse::vertices`] on a null vertex use or vertex so error precedence matches upstream.
pub(crate) fn append_loopuse_vertices(
    b: &Brep,
    lu: LoopuseId,
    attribute: Option<AttributeFilter<'_>>,
    out: &mut Vec<VertexId>,
    seen_overflow: &mut BTreeSet<VertexId>,
) -> Result<()> {
    if attribute.is_some() {
        for v in loopuse::vertices(b, lu, attribute)? {
            out.push(v.ok_or_else(|| null("GetVertices: vertex use without vertex"))?);
        }
        return Ok(());
    }
    match b.loopuse(lu)?.start {
        LoopuseStart::Vertexuse(Some(vu)) => {
            let Some(v) = b.vertexuse(vu)?.vertex else {
                for v in loopuse::vertices(b, lu, None)? {
                    out.push(v.ok_or_else(|| null("GetVertices: vertex use without vertex"))?);
                }
                return Ok(());
            };
            out.push(v);
            return Ok(());
        }
        LoopuseStart::Vertexuse(None) => {
            for v in loopuse::vertices(b, lu, None)? {
                out.push(v.ok_or_else(|| null("GetVertices: vertex use without vertex"))?);
            }
            return Ok(());
        }
        LoopuseStart::Unknown | LoopuseStart::Edgeuse(None) => return Ok(()),
        LoopuseStart::Edgeuse(Some(start)) => {
            let loop_start = out.len();
            let max_steps = b.edgeuses().len();
            let mut steps = 0usize;
            let mut eu = Some(start);
            let mut use_set = false;
            while let Some(cur) = eu {
                if steps > max_steps {
                    return Err(SolidError::invalid_input(
                        "topology::loopuse",
                        "loop use CCW chain does not close",
                    ));
                }
                steps += 1;
                let rec = b.edgeuse(cur)?;
                let Some(vu) = rec.vertexuse else {
                    out.truncate(loop_start);
                    for v in loopuse::vertices(b, lu, None)? {
                        out.push(v.ok_or_else(|| null("GetVertices: vertex use without vertex"))?);
                    }
                    return Ok(());
                };
                let Some(v) = b.vertexuse(vu)?.vertex else {
                    out.truncate(loop_start);
                    for v in loopuse::vertices(b, lu, None)? {
                        out.push(v.ok_or_else(|| null("GetVertices: vertex use without vertex"))?);
                    }
                    return Ok(());
                };
                let is_new = if use_set {
                    seen_overflow.insert(v)
                } else {
                    let slice = out.get(loop_start..).unwrap_or_default();
                    if slice.contains(&v) {
                        false
                    } else {
                        if slice.len() >= 16 {
                            seen_overflow.clear();
                            seen_overflow.extend(slice.iter().copied());
                            seen_overflow.insert(v);
                            use_set = true;
                        }
                        true
                    }
                };
                if is_new {
                    out.push(v);
                }
                eu = rec.ccw;
                if eu == Some(start) {
                    break;
                }
            }
        }
    }
    Ok(())
}

/// `GetEdges`: the edges of each selected loop use ([`loopuse::edges`]: distinct within
/// the loop, in CCW order) appended loop by loop, so an edge two loops share is listed
/// twice; with `attribute` only those holding the attribute. None without face use.
///
/// # Errors
///
/// Those of [`eu1::faceuse_loopuses`] and [`loopuse::edges`];
/// [`SolidError::InvalidInput`] for an edge use without edge.
pub fn edges(
    b: &Brep,
    f: FaceId,
    attribute: Option<AttributeFilter<'_>>,
    tgt_loops_only: bool,
    tgt_loops: Option<&[LoopId]>,
) -> Result<Vec<EdgeId>> {
    // init output
    let mut out = Vec::new();
    let mut seen_overflow = BTreeSet::new();

    // for every UpwardFaceuse->Loopuse
    for_each_selected_loopuse(b, f, tgt_loops_only, tgt_loops, |lu| {
        append_loopuse_edges(b, lu, attribute, &mut out, &mut seen_overflow)
    })?;
    Ok(out)
}

/// Not upstream (tangency-labs/solidcraft#39048): those of `points`, each with its 3D zone
/// tolerance, that lie at a vertex of a face of `b` between two different void regions, within a
/// skin ([`skin_reach_3d`]) of the larger tolerance. Every face of a solid has material on one side,
/// so such a face bounds a piece whose region is marked as void. A body with no such face costs one
/// pass over its faces.
///
/// # Errors
///
/// Those of [`face_side_regions`] and [`vertices`]; [`SolidError::NotFound`] for a dangling id.
pub fn at_faces_between_voids(b: &Brep, points: &[(Point3, f64)]) -> Result<Vec<(Point3, f64)>> {
    let mut corners = Vec::new();
    for f in b.faces().ids() {
        let [Some(x), Some(y)] = face_side_regions(b, f)? else {
            continue;
        };
        if x != y && b.region(x)?.is_void() == 1 && b.region(y)?.is_void() == 1 {
            for v in vertices(b, f, None, false, None)? {
                let v = b.vertex(v)?;
                corners.push((v.point, v.tolerance));
            }
        }
    }
    let at_corner = |&(p, tol): &(Point3, f64)| {
        corners
            .iter()
            .any(|&(q, zone)| p.distance(q) <= skin_reach_3d(tol.max(zone)))
    };
    Ok(points.iter().copied().filter(at_corner).collect())
}

/// `GetVertices`: the vertices of each selected loop use ([`loopuse::vertices`]: the
/// vertex of a vertex loop use, else the distinct start vertices of its edge uses in
/// CCW order) appended loop by loop; with `attribute` only those holding the attribute.
/// None without face use.
///
/// # Errors
///
/// Those of [`eu1::faceuse_loopuses`] and [`loopuse::vertices`];
/// [`SolidError::InvalidInput`] for a vertex use without vertex.
pub fn vertices(
    b: &Brep,
    f: FaceId,
    attribute: Option<AttributeFilter<'_>>,
    tgt_loops_only: bool,
    tgt_loops: Option<&[LoopId]>,
) -> Result<Vec<VertexId>> {
    // init output
    let mut out = Vec::new();
    let mut seen_overflow = BTreeSet::new();

    // for every UpwardLoopuse
    for_each_selected_loopuse(b, f, tgt_loops_only, tgt_loops, |lu| {
        append_loopuse_vertices(b, lu, attribute, &mut out, &mut seen_overflow)
    })?;
    Ok(out)
}

/// `GetUpwardLoopuses`: the loop uses of the upward face use selected as
/// [`eu1::faceuse_loopuses`] selects them (all, the outer one, or the uses of
/// `tgt_loops` on this face use); none without face use.
///
/// # Errors
///
/// Those of [`eu1::faceuse_loopuses`].
pub fn upward_loopuses(
    b: &Brep,
    f: FaceId,
    tgt_loops_only: bool,
    tgt_loops: Option<&[LoopId]>,
) -> Result<Vec<LoopuseId>> {
    selected_loopuses(b, f, tgt_loops_only, tgt_loops)
}

/// Whether face `f` has loop uses ([`upward_loopuses`] of all loops is not empty):
/// whether it has trim boundaries. A trimmed surface cache's point test classifies a
/// solution only on such a face; a face without loop uses keeps every solution. It
/// reads the face use's list in place (the point test asks it per solution).
///
/// # Errors
///
/// Those of [`upward_loopuses`].
pub fn has_loopuses(b: &Brep, f: FaceId) -> Result<bool> {
    match b.face(f)?.faceuse {
        Some(fu) => Ok(!b.faceuse(fu)?.loopuses.is_empty()),
        None => Ok(false),
    }
}

/// `GetUpwardVertexuses`: the vertex uses of each selected loop use
/// ([`loopuse::vertexuses`]) appended loop by loop; none without face use.
///
/// # Errors
///
/// Those of [`eu1::faceuse_loopuses`] and [`loopuse::vertexuses`];
/// [`SolidError::InvalidInput`] for an edge use without vertex use.
pub fn upward_vertexuses(
    b: &Brep,
    f: FaceId,
    tgt_loops_only: bool,
    tgt_loops: Option<&[LoopId]>,
) -> Result<Vec<VertexuseId>> {
    // init output
    let mut out = Vec::new();
    let max_steps = b.edgeuses().len();

    // for every upwardFaceuse->Loopuse
    for_each_selected_loopuse(b, f, tgt_loops_only, tgt_loops, |lu| {
        match b.loopuse(lu)?.start {
            LoopuseStart::Vertexuse(Some(vu)) => out.push(vu),
            LoopuseStart::Vertexuse(None) => {
                return Err(null("GetUpwardVertexuses: edge use without vertex use"));
            }
            LoopuseStart::Unknown | LoopuseStart::Edgeuse(None) => {}
            LoopuseStart::Edgeuse(Some(start)) => {
                let loop_start = out.len();
                let mut steps = 0usize;
                let mut eu = Some(start);
                while let Some(cur) = eu {
                    if steps > max_steps {
                        return Err(SolidError::invalid_input(
                            "topology::loopuse",
                            "loop use CCW chain does not close",
                        ));
                    }
                    steps += 1;
                    let rec = b.edgeuse(cur)?;
                    let Some(vu) = rec.vertexuse else {
                        out.truncate(loop_start);
                        for vu in loopuse::vertexuses(b, lu, None)? {
                            out.push(vu.ok_or_else(|| {
                                null("GetUpwardVertexuses: edge use without vertex use")
                            })?);
                        }
                        return Ok(());
                    };
                    out.push(vu);
                    eu = rec.ccw;
                    if eu == Some(start) {
                        break;
                    }
                }
            }
        }
        Ok(())
    })?;
    Ok(out)
}

/// `GetUpwardEdgeuses`: the edge uses of each selected loop use
/// ([`loopuse::edgeuses`], CCW order) appended loop by loop; none without face use.
///
/// # Errors
///
/// Those of [`eu1::faceuse_loopuses`] and [`loopuse::edgeuses`].
pub fn upward_edgeuses(
    b: &Brep,
    f: FaceId,
    tgt_loops_only: bool,
    tgt_loops: Option<&[LoopId]>,
) -> Result<Vec<EdgeuseId>> {
    // init output
    let mut out = Vec::new();
    let max_steps = b.edgeuses().len();

    // for every upwardFaceuse->Loopuse
    for_each_selected_loopuse(b, f, tgt_loops_only, tgt_loops, |lu| {
        let LoopuseStart::Edgeuse(Some(start)) = b.loopuse(lu)?.start else {
            return Ok(());
        };
        let mut steps = 0usize;
        let mut eu = Some(start);
        while let Some(cur) = eu {
            if steps > max_steps {
                return Err(SolidError::invalid_input(
                    "topology::loopuse",
                    "loop use CCW chain does not close",
                ));
            }
            steps += 1;
            out.push(cur);
            eu = b.edgeuse(cur)?.ccw;
            if eu == Some(start) {
                break;
            }
        }
        Ok(())
    })?;
    Ok(out)
}

// ---- connection ------------------------------------------------------------------------

/// The face of a face use.
fn faceuse_face(b: &Brep, fu: crate::topology::FaceuseId) -> Result<Option<FaceId>> {
    Ok(b.faceuse(fu)?.face)
}

/// `pFaceuse->GetShell()` of a face use upstream dereferences (`None` is the null face
/// use).
fn faceuse_shell(
    b: &Brep,
    fu: Option<crate::topology::FaceuseId>,
) -> Result<Option<crate::topology::ShellId>> {
    let fu = fu.ok_or_else(|| null("IsConnectedTo: face without face use"))?;
    Ok(b.faceuse(fu)?.shell)
}

/// `pFaceuse->GetShell()->GetRegion()`: both dereferenced upstream.
fn faceuse_region(
    b: &Brep,
    fu: Option<crate::topology::FaceuseId>,
) -> Result<Option<crate::topology::RegionId>> {
    let sh = faceuse_shell(b, fu)?.ok_or_else(|| null("IsConnectedTo: face use without shell"))?;
    Ok(b.shell(sh)?.region)
}

/// `IsConnectedTo`: whether the face connects to `target`: itself, one of its face uses,
/// a loop or loop use of it, a vertex or edge on it, a vertex use or edge use of one of
/// its face uses, the shell or region of either face use; `true` for `None` and any
/// other kind.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id; those of [`vertex::faces`] and
/// [`edge::faces`]; [`SolidError::InvalidInput`] where upstream dereferences null: a
/// loop use without face use; for a shell target a missing face use it reaches (the
/// second only when the first's shell is not the target); for a region target also a
/// face use without shell.
pub fn is_connected_to(b: &Brep, f: FaceId, target: Option<EntityRef>) -> Result<bool> {
    // no work - no Topo
    let Some(target) = target else {
        return Ok(true);
    };

    // switch on cpConnectTgt type
    match target {
        EntityRef::Vertexuse(vu) => match vertexuse::faceuse(b, vu)? {
            Some(fu) => Ok(faceuse_face(b, fu)? == Some(f)),
            None => Ok(false),
        },
        EntityRef::Vertex(v) => Ok(vertex::faces(b, v)?.contains(&f)),
        EntityRef::Edgeuse(eu) => match eu1::faceuse(b, eu)? {
            Some(fu) => Ok(faceuse_face(b, fu)? == Some(f)),
            None => Ok(false),
        },
        EntityRef::Edge(e) => Ok(edge::faces(b, e, None)?.contains(&f)),
        EntityRef::Face(x) => Ok(x == f),
        EntityRef::Faceuse(fu) => Ok(faceuse_face(b, fu)? == Some(f)),
        // `pLoop->GetFace()`: through the loop use and its face use (the port's
        // `Loop::face` cache only where those links are missing)
        EntityRef::Loop(l) => {
            let cached = b.loop_(l)?.face;
            Ok(crate::topology::integrity::derived_loop_face(b, l).unwrap_or(cached) == f)
        }
        EntityRef::Loopuse(lu) => {
            let fu = b
                .loopuse(lu)?
                .faceuse
                .ok_or_else(|| null("IsConnectedTo: loop use without face use"))?;
            Ok(faceuse_face(b, fu)? == Some(f))
        }
        EntityRef::Shell(s) => {
            let (fu1, fu2) = super::p2::faceuses(b, f)?;
            Ok(faceuse_shell(b, fu1)? == Some(s) || faceuse_shell(b, fu2)? == Some(s))
        }
        EntityRef::Region(r) => {
            let (fu1, fu2) = super::p2::faceuses(b, f)?;
            Ok(faceuse_region(b, fu1)? == Some(r) || faceuse_region(b, fu2)? == Some(r))
        }
        // arrive here when cpConnectTgt is an unsupported type - return TRUE
        EntityRef::Brep(_) => Ok(true),
    }
}

// ---- line intersection -----------------------------------------------------------------

/// The intervals of [`face_classify_uv_line`] (over `topology::face::p2`'s UV line
/// handles).
type UvLineIntervals = Vec<CurveInterval<UvLineHandle>>;

/// `sm_FaceClassifyUVLine(face, start, end, tol, classification)`: the face
/// classification of the UV line from `start` to `end`, parameterised over `[0, 1]`
/// (its intervals; the status is the error).
fn face_classify_uv_line(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    start: Point2,
    end: Point2,
    tol: f64,
) -> Result<UvLineIntervals> {
    let mut objects = UvLineObjects::new(b, f);
    let mut cc = CurveClassification::new(k);
    crate::query::face::p3::face_classify_uv_line_mut(
        k,
        f,
        &mut objects,
        start,
        end,
        tol,
        &mut cc,
    )?;
    Ok(cc.intervals().to_vec())
}

/// The rectangle of its parameters face `face` is trimmed to, the whole of it and nothing else
/// (not upstream): [`super::p1::find_if_rectangular_trim`]'s, where that is the box of the trims
/// as they are (it clamps to the surface's domain) and its middle is inside the face (it does not
/// read which way round the loop goes, and a loop round a hole of a closed surface is one too).
/// `None` for any other face.
///
/// # Errors
/// Those of the two boxes and of the classification.
pub(crate) fn trimmed_rectangle(
    k: &Kernel,
    brep: &mut Brep,
    face: FaceId,
) -> Result<Option<Extent2d>> {
    /// The share of a side the two boxes may differ by, for the curves' own rounding.
    const SAME: f64 = 1e-6;
    let key_of = |entity| crate::topology::brep::p3::topology_ref(0, entity);
    let trim = super::p1::find_if_rectangular_trim(k, brep, face, &key_of)?;
    let (rectangle, size) = (trim.uv_domain, trim.uv_domain.size());
    if !(trim.rectangular && size.x > 0.0 && size.y > 0.0) {
        return Ok(None);
    }
    let whole =
        super::p1::calculate_uv_domain_from_uv_trim_curves(k, brep, face, false, false, false)?
            .domain;
    let apart = |a: f64, b: f64, side: f64| (a - b).abs() > SAME * side;
    let (lo, hi, wlo, whi) = (rectangle.min(), rectangle.max(), whole.min(), whole.max());
    if apart(lo.x, wlo.x, size.x)
        || apart(hi.x, whi.x, size.x)
        || apart(lo.y, wlo.y, size.y)
        || apart(hi.y, whi.y, size.y)
    {
        return Ok(None);
    }
    let tolerance = tol::zone_tol3d(k, tol::USE_DEFAULT);
    let mut pc = PointClassification::<EntityRef>::new(tolerance);
    let options = PointClassifyOptions {
        src_zone_tol_3d: tolerance,
        do_boundary_intersections: true,
        ..PointClassifyOptions::default()
    };
    point_classify(k, brep, face, rectangle.mid(), &mut pc, options)?;
    Ok((pc.point_class() == PointClassType::Face).then_some(rectangle))
}

/// Access to a face's exact trim intervals and surface derivatives within one kernel call.
pub struct TrimmedFace<'a> {
    kernel: &'a Kernel,
    brep: &'a mut Brep,
    face: FaceId,
    bounds: Extent2d,
    natural: Extent2d,
    rectangular: bool,
    reverse: bool,
}

/// The position, oriented unit normal and area scale of a face at one parameter.
pub struct FaceSurfaceSample {
    /// Position on the surface definition.
    pub point: Point3,
    /// Unit normal in the chosen face use's sense.
    pub normal: Vec3,
    /// Length of the cross product of the surface derivatives.
    pub jacobian: f64,
}

impl<'a> TrimmedFace<'a> {
    /// Open the face in the supplied use's sense. Making missing UV trims is the only
    /// preparation needed before measuring. A face needs a finite two-dimensional domain.
    ///
    /// # Errors
    /// Invalid face, face use, or domain, or failure to prepare the trim curves.
    pub fn new(
        kernel: &'a Kernel,
        brep: &'a mut Brep,
        face: FaceId,
        outward: crate::topology::FaceuseId,
    ) -> Result<Self> {
        let use_ = brep.faceuse(outward)?;
        if use_.face != Some(face) || use_.orientation == OrientType::Unknown {
            return Err(null("the face use does not give an oriented face"));
        }
        let reverse = use_.orientation == OrientType::Opposite;
        let natural = super::p2::surface(brep, face)?
            .ok_or_else(|| null("the face has no surface"))?
            .natural_uv_domain_with_nurb(kernel)?;
        let rectangular = super::p2::rectangular_trim(brep, face)? == 1;
        let bounds = if rectangular {
            super::p2::uv_domain(brep, face)?
        } else {
            super::p1::calculate_uv_domain_from_uv_trim_curves(
                kernel, brep, face, false, false, false,
            )?
            .domain
        };
        let lo = bounds.min();
        let hi = bounds.max();
        let widths = [hi.x - lo.x, hi.y - lo.y];
        if !widths.into_iter().all(|w| w.is_finite() && w > 0.0) {
            return Err(null("the face does not have a finite parameter box"));
        }
        Ok(Self {
            kernel,
            brep,
            face,
            bounds,
            natural,
            rectangular,
            reverse,
        })
    }

    /// The face with its rectangle looked for where its record does not say whether it is trimmed
    /// to one ([`trimmed_rectangle`]), as an imported face's does not: its lines then need no
    /// classification. The face as it was where it is none, or that cannot be told.
    ///
    /// # Errors
    /// A cancellation.
    pub fn with_rectangle(mut self) -> Result<Self> {
        if self.rectangular
            || super::p2::rectangular_trim(self.brep, self.face)? != super::p2::UNSURE
        {
            return Ok(self);
        }
        let found = trimmed_rectangle(self.kernel, self.brep, self.face);
        if let Some(rectangle) = crate::query::face::p1::probe(found)?.flatten() {
            self.bounds = rectangle;
            self.rectangular = true;
        }
        Ok(self)
    }

    /// Parameter ranges in u, v order.
    pub fn uv_bounds(&self) -> [[f64; 2]; 2] {
        let lo = self.bounds.min();
        let hi = self.bounds.max();
        [[lo.x, hi.x], [lo.y, hi.y]]
    }

    /// The spans of this iso-u line inside the face, in ascending v order.
    ///
    /// # Errors
    /// Non-finite input or failure to classify the line against the trim curves.
    pub fn v_spans(&mut self, u: f64) -> Result<Vec<[f64; 2]>> {
        self.kernel.check_cancelled(OP)?;
        if !u.is_finite() {
            return Err(null("non-finite face parameter"));
        }
        let [[u0, u1], [v0, v1]] = self.uv_bounds();
        if !(u0..=u1).contains(&u) {
            return Ok(Vec::new());
        }
        if self.rectangular {
            return Ok(vec![[v0, v1]]);
        }
        let intervals = face_classify_uv_line(
            self.kernel,
            self.brep,
            self.face,
            Point2::new(u, v0),
            Point2::new(u, v1),
            tol::zone_tol3d(self.kernel, tol::USE_DEFAULT),
        )?;
        Ok(intervals
            .iter()
            .filter(|i| i.mid.point_class() == PointClassType::Face)
            .filter_map(|i| {
                let at = |t: f64| v0 + t.clamp(0.0, 1.0) * (v1 - v0);
                let low = at(i.interval.min());
                let high = at(i.interval.max());
                (low < high).then_some([low, high])
            })
            .collect())
    }

    /// Evaluate the surface definition at one parameter. The caller can use the iso-u spans
    /// or trim curves to choose parameters on the face.
    ///
    /// # Errors
    /// Non-finite input, a degenerate normal, or failure to evaluate the surface.
    pub fn sample(&self, uv: [f64; 2]) -> Result<FaceSurfaceSample> {
        if !uv.into_iter().all(f64::is_finite) {
            return Err(null("non-finite face parameter"));
        }
        let [u, v] = uv;
        let uv = Point2::new(u, v);
        if !self.natural.contains_point(uv, 0.0) {
            return Err(null("the parameter is outside the surface domain"));
        }
        let surface = super::p2::surface(self.brep, self.face)?
            .ok_or_else(|| null("the face has no surface"))?;
        let _exact = crate::surface::procedural_blend::NetScope::exact(self.kernel);
        let mut derivatives = [Vec3::UNDEF; 4];
        // The area element needs the derivatives themselves, including zero at a pole.
        let flags = EvaluateFlags {
            u_side: Side::Left,
            v_side: Side::Left,
            only_upper_half: true,
            non_zero_tangents: false,
        };
        let uv = self.natural.clamp_point(uv);
        surface.evaluate_into(self.kernel, uv, 1, 1, flags, &mut derivatives)?;
        let [point, dv, du, _] = derivatives;
        let area = du.cross(dv);
        if ![area.x, area.y, area.z].into_iter().all(f64::is_finite) {
            return Err(null("the area derivatives are not finite"));
        }
        let (jacobian, normal) = match area.length_and_unit() {
            Some((area, normal)) => (area, normal),
            None => (
                0.0,
                crate::query::brep::evaluate_surface_normal(self.kernel, Some(surface), uv)?,
            ),
        };
        let normal = if self.reverse { -normal } else { normal };
        if ![
            point.x, point.y, point.z, normal.x, normal.y, normal.z, jacobian,
        ]
        .into_iter()
        .all(f64::is_finite)
        {
            return Err(null("the face sample is not finite"));
        }
        Ok(FaceSurfaceSample {
            point,
            normal,
            jacobian,
        })
    }

    /// UV samples of the face's oriented trims, including every curve endpoint.
    ///
    /// # Errors
    /// Invalid sample count or failure to prepare or evaluate a trim curve.
    pub fn boundary_samples(&mut self, samples_per_curve: u16) -> Result<Vec<[f64; 2]>> {
        if !(2..=257).contains(&samples_per_curve) {
            return Err(null("use 2 to 257 samples per trim curve"));
        }
        let boundary = super::p1::create_oriented_trim_boundary(
            self.kernel,
            self.brep,
            self.face,
            true,
            true,
            None,
            &|entity| crate::topology::brep::p3::topology_ref(0, entity),
        )?;
        let mut points = Vec::new();
        for curve in boundary.curves {
            self.kernel.check_cancelled(OP)?;
            let range = curve.natural_interval();
            for i in 0..samples_per_curve {
                let fraction = f64::from(i) / f64::from(samples_per_curve - 1);
                let t = range.min() + fraction * (range.max() - range.min());
                let p = curve.evaluate_point(self.kernel, t)?;
                points.push([p.x, p.y]);
            }
        }
        Ok(points)
    }

    /// How long the face's parameter box is on the surface across u and across v: the largest
    /// length of the surface's first derivative in each parameter over a grid of
    /// [`LENGTH_GRID`] × [`LENGTH_GRID`] points of the box, times the box's width in that
    /// parameter. An estimate from samples, not a bound: [`TrimmedFace::area_samples`] takes it
    /// to choose how finely to cut the box, never to decide whether a point is on the face.
    ///
    /// # Errors
    /// Failure to evaluate the surface.
    pub fn parameter_lengths(&self) -> Result<[f64; 2]> {
        let [[u0, u1], [v0, v1]] = self.uv_bounds();
        let surface = super::p2::surface(self.brep, self.face)?
            .ok_or_else(|| null("the face has no surface"))?;
        let _exact = crate::surface::procedural_blend::NetScope::exact(self.kernel);
        let flags = EvaluateFlags {
            u_side: Side::Left,
            v_side: Side::Left,
            only_upper_half: true,
            non_zero_tangents: false,
        };
        let mut most = [0.0f64; 2];
        let step = 1.0 / f64::from(LENGTH_GRID - 1);
        for i in 0..LENGTH_GRID {
            self.kernel.check_cancelled(OP)?;
            let u = u0 + f64::from(i) * step * (u1 - u0);
            for j in 0..LENGTH_GRID {
                let v = v0 + f64::from(j) * step * (v1 - v0);
                let mut derivatives = [Vec3::UNDEF; 4];
                let uv = self.natural.clamp_point(Point2::new(u, v));
                surface.evaluate_into(self.kernel, uv, 1, 1, flags, &mut derivatives)?;
                let [_, dv, du, _] = derivatives;
                most[0] = most[0].max(du.length());
                most[1] = most[1].max(dv.length());
            }
        }
        let lengths = [most[0] * (u1 - u0), most[1] * (v1 - v0)];
        if !lengths.into_iter().all(f64::is_finite) {
            return Err(null("the face's parameter lengths are not finite"));
        }
        Ok(lengths)
    }

    /// Points of the trimmed face, each with the area of the face it stands for, by the midpoint
    /// rule: the parameter box is cut into `counts[0]` equal strips across u; the middle iso-u
    /// line of each strip is cut, span by span inside the trims ([`TrimmedFace::v_spans`]), into
    /// equal pieces no longer than the box's height in v over `counts[1]` (at least one a span);
    /// the point at the middle of each piece stands for the strip's width times the piece's
    /// length times the area element there ([`FaceSurfaceSample::jacobian`]). The areas sum to
    /// the midpoint rule's value of the face's area, which tends to it as the counts grow. Then
    /// the points of its trims, standing for no area ([`TrimmedFace::boundary_samples`], each
    /// curve at twice the larger count plus one points, from 2 to 257, its ends among them,
    /// evaluated at their parameters clamped to the surface's domain):
    /// the middles of the pieces keep half a piece from the edges, where two faces meet, and the
    /// vertices.
    ///
    /// The points of the strips from the `from`th on, until there are `about` of them or more (a
    /// strip is not split), with the strip to go on from; the trims' come with the last strip's,
    /// and then there is none to go on from.
    ///
    /// # Errors
    /// Counts of zero, or failure to classify a line, sample a trim or evaluate the surface.
    pub fn area_samples(
        &mut self,
        counts: [u32; 2],
        from: u32,
        about: usize,
    ) -> Result<AreaStrips> {
        let [nu, nv] = counts;
        if nu == 0 || nv == 0 {
            return Err(null("cut the face into at least one piece each way"));
        }
        let [[u0, u1], [v0, v1]] = self.uv_bounds();
        let du = (u1 - u0) / f64::from(nu);
        let longest = (v1 - v0) / f64::from(nv);
        let mut out = Vec::new();
        for i in from..nu {
            if out.len() >= about.max(1) {
                return Ok((out, Some(i)));
            }
            let u = u0 + (f64::from(i) + 0.5) * du;
            for [a, b] in self.v_spans(u)? {
                let pieces = ((b - a) / longest).ceil().max(1.0).min(f64::from(nv));
                let dv = (b - a) / pieces;
                for j in (0..nv).map(f64::from).take_while(|j| *j < pieces) {
                    self.kernel.check_cancelled(OP)?;
                    let s = self.sample([u, a + (j + 0.5) * dv])?;
                    out.push((s.point, s.jacobian * du * dv));
                }
            }
        }
        let along = nu.max(nv).saturating_mul(2).saturating_add(1).clamp(2, 257);
        let along = u16::try_from(along).unwrap_or(257);
        let trims = self.boundary_samples(along)?;
        // Only the point of a trim's sample is wanted: its normal may be undefined (an apex),
        // and a trim's parameters may stray from the surface's domain by a rounding.
        let surface = super::p2::surface(self.brep, self.face)?
            .ok_or_else(|| null("the face has no surface"))?;
        let _exact = crate::surface::procedural_blend::NetScope::exact(self.kernel);
        for [u, v] in trims {
            self.kernel.check_cancelled(OP)?;
            let uv = self.natural.clamp_point(Point2::new(u, v));
            out.push((surface.evaluate_point(self.kernel, uv)?, 0.0));
        }
        Ok((out, None))
    }
}

/// Points of a face, each with the area it stands for, and the strip the rest start at, if any
/// ([`TrimmedFace::area_samples`]).
pub type AreaStrips = (Vec<(Point3, f64)>, Option<u32>);

/// Points a side of [`TrimmedFace::parameter_lengths`]' grid has: the corners and middle of
/// the box and the quarters between, so a surface whose derivative peaks inside the box (a
/// bulge in a spline) is read there too.
const LENGTH_GRID: u32 = 9;

/// The class of the UV point `uv` of face `f` (`SmFace::PointClassify(uv, tol, true,
/// true, pc)` into a classification of tolerance `tol`, status ignored).
fn classify_uv_point(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    uv: Point2,
    tol: f64,
    trim_cache: Option<&mut TrimSrfCache<EntityRef>>,
) -> Result<PointClassType> {
    let mut pc = PointClassification::new(tol);
    let opts = PointClassifyOptions {
        src_zone_tol_3d: tol,
        do_boundary_intersections: true,
        use_uv_classification: true,
        trim_cache,
        ..PointClassifyOptions::default()
    };
    match point_classify(k, b, f, uv, &mut pc, opts) {
        Err(e) if must_propagate(&e) => Err(e),
        _ => Ok(pc.point_class()),
    }
}

/// `GlobalLineIntersect`: the intersections of the line `line_point + t * line_vector`
/// (bounded by `line_interval` when given) with the face: the solutions of the face's
/// surface over `uv_domain` (all of them, `bFireRay` off), keeping the single values whose
/// UV point classifies to the face and replacing each range by its subranges whose
/// middle classifies to the face (parameters interpolated linearly); with `fire_ray`
/// only the first. Each solution holds the line parameter then the surface `(u, v)`.
///
/// # Errors
///
/// Those of [`Surface::global_line_intersect`] (returned as upstream returns the
/// surface's status) and of the face classifications;
/// [`SolidError::InvalidInput`] for a face without surface (upstream dereferences null)
/// and for a range whose UV line classification has no interval.
///
/// [`Surface::global_line_intersect`]: crate::surface::surface::Surface::global_line_intersect
#[allow(clippy::too_many_arguments)]
pub fn global_line_intersect<O: SolutionObject>(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    surface: O,
    uv_domain: &Extent2d,
    line_point: Point3,
    line_vector: Vec3,
    line_interval: Option<&Extent1d>,
    fire_ray: bool,
    src_zone_tol_3d: f64,
) -> Result<SolutionArray<O>> {
    global_line_intersect_with(
        k,
        b,
        f,
        surface,
        None,
        uv_domain,
        line_point,
        line_vector,
        line_interval,
        fire_ray,
        src_zone_tol_3d,
    )
}

/// [`global_line_intersect`] with the face surface's cache kept by the caller in
/// `held` across calls, as upstream keeps it on the surface (see
/// [`Surface::global_line_intersect_held`]). `held` must only be used with this face,
/// whose surface the caller does not change between the calls, and the same `surface`
/// handle.
///
/// # Errors
///
/// As [`global_line_intersect`].
///
/// [`Surface::global_line_intersect_held`]: crate::surface::surface::Surface::global_line_intersect_held
#[allow(clippy::too_many_arguments)]
pub fn global_line_intersect_held<O: SolutionObject>(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    surface: O,
    held: &mut HeldSolveCache<O>,
    uv_domain: &Extent2d,
    line_point: Point3,
    line_vector: Vec3,
    line_interval: Option<&Extent1d>,
    fire_ray: bool,
    src_zone_tol_3d: f64,
) -> Result<SolutionArray<O>> {
    global_line_intersect_with(
        k,
        b,
        f,
        surface,
        Some(held),
        uv_domain,
        line_point,
        line_vector,
        line_interval,
        fire_ray,
        src_zone_tol_3d,
    )
}

/// The face's trimmed surface cache as its surface's line solve fetches it
/// (`smsurf_GetSurfaceCache(pSurface)`), named by `surface` in the solve.
struct FaceLineCache<'b, O> {
    b: &'b mut Brep,
    f: FaceId,
    surface: O,
    /// The face surface's cache, once fetched; given back to the surface after the
    /// solve.
    trim: Option<FaceSurfaceCache>,
    /// Whether the fast drop's trim test runs, once decided
    /// ([`crate::intersect::point_class::live_face_fast_drop_test`]).
    fast_drop_on: Option<bool>,
}

impl<O: SolutionObject> FaceSolveCache<O> for FaceLineCache<'_, O> {
    fn build(&mut self, k: &Kernel) -> Result<SurfaceCache<O>> {
        // the face's trimmed cache (kept on the surface), its tree built (GetTree); the
        // surface needs a name in the cache's object space: after the build every
        // node's `mBA_pSurface` is the cache surface (the polar boxes of the leaf solves
        // are computed on it)
        let mut lease = face_surface_cache(k, self.b, self.f)?;
        let built = face_cache_tree(k, self.b, self.f, &mut lease.cache);
        let surface = self.surface;
        let solve_cache = built.and_then(|()| {
            let mut c = lease.cache.base().map_handles(|_| Ok(surface))?;
            c.set_surface_handle(Some(surface));
            Ok(c)
        });
        self.trim = Some(lease);
        solve_cache
    }

    fn point_test(&mut self, k: &Kernel, uv: Point2) -> Result<bool> {
        let trim = &self
            .trim
            .as_ref()
            .ok_or_else(|| null("GlobalLineIntersect: point test without cache"))?
            .cache;
        // PointTest(uv, ok, NULL, NULL): the face's zone tolerance
        let (ok, _) = trim.point_test_in(
            k,
            &mut BrepCacheFace {
                b: &mut *self.b,
                f: self.f,
            },
            uv,
            None,
        )?;
        Ok(ok)
    }

    fn fast_drop_test(&mut self, k: &Kernel, uv: Point2, src_tol: f64) -> Result<bool> {
        // the test runs as the cache the solve holds says (the face's surface has no cache
        // to look at while the solve holds it)
        if self.fast_drop_on.is_none() {
            if let Some(lease) = &self.trim {
                let base = lease.cache.base();
                self.fast_drop_on = Some(
                    !self.b.is_surface_owner_cleared(self.f)
                        && lease.trimmed
                        && base.point_test_enabled
                        && !base.face_was_modified,
                );
            }
        }
        crate::intersect::point_class::live_face_fast_drop_test(
            k,
            self.b,
            self.f,
            &mut self.fast_drop_on,
            uv,
            src_tol,
        )
    }
}

/// The body of [`global_line_intersect`] and [`global_line_intersect_held`].
#[allow(clippy::too_many_arguments)]
fn global_line_intersect_with<O: SolutionObject>(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    surface: O,
    held: Option<&mut HeldSolveCache<O>>,
    uv_domain: &Extent2d,
    line_point: Point3,
    line_vector: Vec3,
    line_interval: Option<&Extent1d>,
    fire_ray: bool,
    src_zone_tol_3d: f64,
) -> Result<SolutionArray<O>> {
    // the double becomes the `SmZoneTol3d` parameter: `fabs`, and `SM_USE_DEFAULT` -> the
    // system zone tolerance
    let src_zone_tol_3d = tol::zone_tol3d(k, src_zone_tol_3d);

    // First find the solutions with the underlying surface
    // Note: pass False as the bFireRay argument, otherwise it will return
    // only the first hit in the surface, and that might not be in this Face.
    let face_surface = b
        .face(f)?
        .surface
        .as_ref()
        .ok_or_else(|| null("GlobalLineIntersect: face without surface"))?
        .clone_for_evaluation()?;
    // A surface with a face solves on the face's trimmed cache, kept on the surface:
    // a cache held by the caller stands only for a surface without face.
    let held = match held {
        Some(held) if face_surface.face()?.is_none() => Some(held),
        _ => None,
    };
    let mut solutions = if let Some(held) = held {
        face_surface.global_line_intersect_held(
            k,
            surface,
            held,
            uv_domain,
            line_point,
            line_vector,
            line_interval,
            false,
            src_zone_tol_3d,
        )?
    } else {
        let mut face_cache = FaceLineCache {
            b: &mut *b,
            f,
            surface,
            trim: None,
            fast_drop_on: None,
        };
        let solutions = face_surface.global_line_intersect_built(
            k,
            surface,
            &mut face_cache,
            uv_domain,
            line_point,
            line_vector,
            line_interval,
            false,
            src_zone_tol_3d,
        );
        // the cache goes back to the surface (PointClassify below finds it there)
        if let Some(lease) = face_cache.trim.take() {
            lease.release();
        }
        solutions?
    };

    // If there are no solutions then return whatever the surface method returns.
    if solutions.is_empty() {
        return Ok(solutions);
    }

    // - Don't actually remove elements within the loop,
    //   just keep track of which ones will be removed.
    // - When adding elements, add just after the current one: should be in order.
    let mut removal_indices: Vec<usize> = Vec::new();

    // Now remove solutions that are not active on face
    let mut ii = 0usize;
    while ii < solutions.len() {
        let sol = solutions
            .get(ii)
            .copied()
            .ok_or_else(|| null("GlobalLineIntersect: solution index"))?;

        if sol.solution_type == SolutionType::SingleValue {
            // Get uv on surface
            let uv = Point2::new(sol.start.parameters[1], sol.start.parameters[2]);
            if classify_uv_point(k, b, f, uv, src_zone_tol_3d, None)? == PointClassType::Unknown {
                removal_indices.push(ii);
                ii += 1;
                continue;
            }
        } else if sol.solution_type == SolutionType::RangeOfValues {
            // Classify the Surface Range against the Face.
            // Remove the Surface Range solution and replace with
            // every curve interval that classifies to the Face.
            let crv_prm0 = sol.start.parameters[0];
            let crv_prm1 = sol.end.parameters[0];
            let uv_start = Point2::new(sol.start.parameters[1], sol.start.parameters[2]);
            let uv_end = Point2::new(sol.end.parameters[1], sol.end.parameters[2]);
            let cc = match face_classify_uv_line(k, b, f, uv_start, uv_end, src_zone_tol_3d) {
                Ok(cc) => Some(cc),
                Err(e) if must_propagate(&e) => return Err(e),
                Err(_) => None,
            };

            if let Some(cc) = cc {
                // If only a single solution, then the entire segment classified
                // the same, so just check the midpoint of that segment.
                let num_segs = cc.len();
                if num_segs <= 1 {
                    let first = cc
                        .first()
                        .ok_or_else(|| null("GlobalLineIntersect: empty UV line classification"))?;
                    if first.mid.point_class() != PointClassType::Face {
                        removal_indices.push(ii);
                    }
                    ii += 1;
                    continue;
                }

                // We will remove this one, and possibly add subsets of it.
                removal_indices.push(ii);

                // Insert just after the current segment.
                let mut insert_idx = ii + 1;
                for ivl in &cc {
                    if ivl.mid.point_class() == PointClassType::Face {
                        // Copy the whole surface range solution,
                        // and adjust start and end parameters.
                        let mut s = sol;
                        let t0 = ivl.interval.min();
                        let t1 = ivl.interval.max();

                        s.start.parameters[0] = crv_prm0 + t0 * (crv_prm1 - crv_prm0);
                        s.end.parameters[0] = crv_prm0 + t1 * (crv_prm1 - crv_prm0);

                        // Since the line is linear, we can just interpolate linearly.
                        let uv = uv_start + t0 * (uv_end - uv_start);
                        s.start.parameters[1] = uv.x;
                        s.start.parameters[2] = uv.y;

                        let uv = uv_start + t1 * (uv_end - uv_start);
                        s.end.parameters[1] = uv.x;
                        s.end.parameters[2] = uv.y;

                        solutions.insert_at(insert_idx, &s, 1);
                        insert_idx += 1;

                        // But: don't check this subset (that we just added) again
                        // on the next iteration.
                        ii += 1;
                    }
                } // end for each CurveClassification within this Range solution.
            } // end if sm_FaceClassifyUVLine() succeeded.
        } // end if Range solution
        ii += 1;
    } // end for each solution

    // Now remove the indicated elements, the higher ones first.
    for &jj in removal_indices.iter().rev() {
        solutions.remove_at(jj, 1);
    }

    // Now, if indicated, return only the first valid solution if more than one.
    if fire_ray && solutions.len() > 1 {
        solutions.set_size(1);
    }
    Ok(solutions)
}

// ---- vertex sector ---------------------------------------------------------------------

/// `SmClassifyProblem` (`SmCurveClass.h`), co-ported by `query.face_p1`.
pub use crate::query::face::p1::ClassifyProblem;

/// The inputs of [`find_vertex_sector`] (`FindVertexSector`'s arguments).
#[derive(Debug, Clone, Copy)]
pub struct FindVertexSectorArgs<'a> {
    /// `cpVertex`: the face vertex the curve crosses.
    pub vertex: VertexId,
    /// `cr3DCurve`: the curve being classified (a 2D curve is lifted onto the face's
    /// surface).
    pub curve: &'a Curve,
    /// `cpUVCurve`: the optional associated UV curve.
    pub uv_curve: Option<&'a Curve>,
    /// `dCurveParameterAtVertex`: the curve parameter at the vertex crossing.
    pub param_at_vertex: f64,
    /// `dCurveParameterIvlEnd`: the limit of the curve parameter examined.
    pub param_ivl_end: f64,
    /// `eCurveOrientation`: [`OrientType::Same`] classifies the curve forwards from the
    /// vertex, [`OrientType::Opposite`] backwards.
    pub orientation: OrientType,
    /// `sZoneTol3d`: the zone tolerance of the curve's source object.
    pub zone_tol_3d: f64,
    /// `bValidateSector`: test every sector (`false`: take a single sector as is).
    pub validate_sector: bool,
    /// `bUVSpaceOkay` (upstream default `TRUE`): UV space classification may be tried.
    pub uv_space_okay: bool,
}

/// What [`find_vertex_sector`] found.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct VertexSector {
    /// `rpVUOfSector`: the vertex use (on the upward face use) whose sector holds the
    /// curve, `None` when the curve is not inside the face.
    pub vertexuse: Option<VertexuseId>,
    /// `rbPossibleProblem`: the answer cannot be trusted for important decisions.
    pub possible_problem: bool,
    /// `reClassifyProblem`: why, when [`VertexSector::possible_problem`].
    pub problem: ClassifyProblem,
}

/// `SmFace::SectorClassifyCurveOn(eu1, p1, tol1, SAME, eu2, p2, tol2, OPPOSITE, curve,
/// ivl, orient, tol, singular, uv, ...)`: `(inside, problem, cause)`.
#[allow(clippy::too_many_arguments)]
fn sector_classify_curve_on(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    eu1: EdgeuseId,
    eu1_param: f64,
    eu1_tol: f64,
    eu2: EdgeuseId,
    eu2_param: f64,
    eu2_tol: f64,
    curve: &Curve,
    interval: &Extent1d,
    orientation: OrientType,
    zone_tol_3d: f64,
    on_singularity: bool,
    singular_uv: Point2,
    uv_space_okay: bool,
) -> Result<(bool, bool, ClassifyProblem)> {
    use crate::query::face::p3::{self as qf3, SectorClassifyInput, SectorEdgeuse};
    let r = qf3::sector_classify_curve_on(
        k,
        b,
        f,
        &SectorClassifyInput {
            eu1: SectorEdgeuse {
                edgeuse: eu1,
                param: eu1_param,
                zone_tol_3d: eu1_tol,
                orientation: OrientType::Same,
            },
            eu2: SectorEdgeuse {
                edgeuse: eu2,
                param: eu2_param,
                zone_tol_3d: eu2_tol,
                orientation: OrientType::Opposite,
            },
            curve,
            curve_interval: *interval,
            curve_orientation: orientation,
            curve_zone_tol_3d: zone_tol_3d,
            on_singularity,
            singularity_uv: singular_uv,
            uv_space_okay,
        },
    )?;
    Ok((r.inside, r.possible_problem, r.problem))
}

/// `smos_Min(a, b)`: `a < b ? a : b`.
fn min_of(a: f64, b: f64) -> f64 {
    if a < b {
        a
    } else {
        b
    }
}

/// `smos_Max(a, b)`: `a > b ? a : b`.
fn max_of(a: f64, b: f64) -> f64 {
    if a > b {
        a
    } else {
        b
    }
}

/// `SmTol::GetZoneTol3d(GetSurface())`: the face's tolerance when the surface has a
/// face (a face's surface is owned by that face), else the system zone tolerance.
fn surface_zone_tol_3d(k: &Kernel, b: &Brep, f: FaceId, surface: &Surface) -> Result<f64> {
    if surface.face()?.is_some() {
        super::p2::tolerance(b, f)
    } else {
        Ok(tol::zone_tol_3d(k, SmallTopoType::NormalSize))
    }
}

/// `GetSingularities(&poles)` of the face's surface (status ignored, keeping
/// [`SolidError::Unported`]): the singular sides and the four pole points (undefined
/// where not singular). A face-owned surface takes its tolerance from the face.
fn surface_singularities(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    surface: &Surface,
) -> Result<(u64, [Point3; 4])> {
    let r = if surface.face()?.is_some() {
        surface.get_singularities_of_face(k, super::p2::tolerance(b, f)?, true, false)
    } else {
        surface.get_singularities(k, true, false)
    };
    match r {
        Ok(s) => Ok((
            u64::from(s.singular),
            s.pole_points.unwrap_or([Vec3::UNDEF; 4]),
        )),
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        // a failing evaluation inside it leaves its initial outputs (SM_SS_NONE)
        Err(_) => Ok((SS_NONE, [Vec3::UNDEF; 4])),
    }
}

/// `GetSurface()->IsSingularity(uv, rDir)` (defaults `SM_EFF_ZERO`, `FALSE`), with the
/// singular sides of a face-owned surface computed from the face's tolerance.
fn surface_is_singularity(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    surface: &Surface,
    uv: Point2,
) -> Result<(bool, SurfParamType)> {
    let s = if surface.face()?.is_some() {
        let (sides, poles) = surface_singularities(k, b, f, surface)?;
        surface.is_singularity_with_poles(k, uv, sides, Some(&poles), EFF_ZERO, false)?
    } else {
        surface.is_singularity(k, uv, EFF_ZERO, false)?
    };
    Ok((s.singular, s.direction))
}

/// `NormalizedEvaluate(t, TRUE, rPnt, NULL, bUVSpaceOkay)`'s UV point.
fn eu_uv_at(
    k: &Kernel,
    b: &mut Brep,
    eu: EdgeuseId,
    t: f64,
    uv_space_okay: bool,
) -> Result<Point2> {
    let p = eu3::normalized_evaluate(k, b, eu, t, true, false, uv_space_okay)?.point;
    Ok(Point2::new(p.x, p.y))
}

/// The closure state `FindVertexSector` computes once: `IsClosed` of the face's UV
/// domain in each direction and the seam curves `CreateSeamCurve` builds.
struct Closure {
    closed_u: bool,
    closed_v: bool,
    seam_u: Option<Curve>,
    seam_v: Option<Curve>,
}

fn closure_of(k: &Kernel, surface: &Surface, uv_domain: &Extent2d) -> Result<Closure> {
    let closed_u = surface
        .is_closed(k, uv_domain, SurfParamType::U, None, false)?
        .0;
    let closed_v = surface
        .is_closed(k, uv_domain, SurfParamType::V, None, false)?
        .0;
    let seam_u = surface
        .create_seam_curve(k, SurfParamType::U, closed_u)?
        .map(Curve::from);
    let seam_v = surface
        .create_seam_curve(k, SurfParamType::V, closed_v)?
        .map(Curve::from);
    Ok(Closure {
        closed_u,
        closed_v,
        seam_u,
        seam_v,
    })
}

/// `pSeam->DropPoint(natural interval, point, NULL, tol, NULL, bSuccess, t, rdDist,
/// SM_SO_MINIMIZE)`'s distance (status ignored: `dist` stays as it was), upstream
/// dereferencing a null seam curve.
fn seam_distance(
    k: &Kernel,
    seam: Option<&Curve>,
    point: Point3,
    tol: f64,
    dist: f64,
) -> Result<f64> {
    let seam = seam.ok_or_else(|| null("FindVertexSector: closed surface without seam curve"))?;
    match seam.drop_point(
        k,
        &seam.natural_interval(),
        point,
        None,
        tol,
        None,
        SolverOperation::Minimize,
    ) {
        Ok(d) => Ok(d.distance),
        Err(e) if must_propagate(&e) => Err(e),
        Err(_) => Ok(dist),
    }
}

/// The face's surface, which upstream dereferences.
fn face_surface(b: &Brep, f: FaceId) -> Result<Surface> {
    b.face(f)?
        .surface
        .clone()
        .ok_or_else(|| null("FindVertexSector: face without surface"))
}

/// `FindVertexSector`: for a curve on the face that crosses face vertex
/// `args.vertex`, the sector of the upward face use's vertex uses at the vertex the
/// curve segment (from `args.param_at_vertex` towards `args.param_ivl_end` in
/// `args.orientation`) runs into; `None` when it is not inside the face. A single
/// sector is taken without work unless `args.validate_sector` (or it is a strut or a
/// loop vertex use); otherwise each sector is tested, skipping those on the other side
/// of a seam, and the curve is classified against its two edge uses.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id; [`SolidError::InvalidInput`] for a 2D
/// curve on a face without surface, a
/// vertex use without edge use, an edge use without edge or CW edge use, a closed
/// surface without seam curve, and a curve tangent upstream reads uninitialised; the
/// errors of the evaluations upstream checks (`SER`); [`SolidError::Unported`]
/// (module docs).
#[allow(clippy::too_many_lines)]
pub fn find_vertex_sector(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    args: FindVertexSectorArgs<'_>,
) -> Result<VertexSector> {
    let FindVertexSectorArgs {
        vertex: v,
        curve: curve_3d,
        uv_curve,
        param_at_vertex,
        param_ivl_end,
        orientation,
        zone_tol_3d,
        validate_sector,
        uv_space_okay,
    } = args;
    // the double becomes the `SmZoneTol3d` parameter: `fabs`, and `SM_USE_DEFAULT` -> the
    // system zone tolerance
    let zone_tol_3d = tol::zone_tol3d(k, zone_tol_3d);

    // work in 3d: when cr3DCurve's domain_dim == 2, use it as an SmCrvOnSurf object
    let lifted;
    let curve: &Curve = if curve_3d.dim() == 2 {
        let surface = b
            .face(f)?
            .surface
            .as_ref()
            .ok_or_else(|| null("FindVertexSector: face without surface"))?
            .clone_for_evaluation()?;
        lifted = Curve::from(CrvOnSurf::new(
            k,
            curve_3d.clone_for_evaluation()?,
            surface,
            None,
            0,
        )?);
        &lifted
    } else {
        curve_3d
    };

    // initialize output
    let mut out = VertexSector::default();

    // get curve interval to be classified, determined by CurveOrientation (SetMinMax's
    // status is ignored: a reversed pair leaves the natural interval)
    let natural = curve_3d.natural_interval();
    let mut ivl = natural;
    let _ = if orientation == OrientType::Same {
        ivl.set_min_max(param_at_vertex, min_of(param_ivl_end, natural.max()))
    } else {
        ivl.set_min_max(max_of(param_ivl_end, natural.min()), param_at_vertex)
    };

    // get upward faceuse and face domain
    let upward_fu = b.face(f)?.faceuse;
    let uv_domain = b.face(f)?.uv_domain;

    // let sTestVU = all Vertexuses that share the upward faceuse
    let mut test_vu: Vec<VertexuseId> = Vec::new();
    for vu in vertex::vertexuses(b, v)? {
        if vertexuse::faceuse(b, vu)? == upward_fu {
            test_vu.push(vu);
        }
    }

    // low work - no sectors on upward face
    let [first, ..] = test_vu[..] else {
        return Ok(out);
    };

    // low work: one sector on upward face and (no need to validate, or a strut, or a
    // loop vertexuse) - use single sector as the classification
    if test_vu.len() == 1
        && (!validate_sector
            || vertexuse::is_strut_vertexuse(b, first)?
            || vertexuse::is_loop_vertexuse(b, first)?)
    {
        out.vertexuse = Some(first);
        return Ok(out);
    }

    // get 3DCurve SurfaceUVPoint when given cpUVCurve
    let mut vertex_uv = Point2::new(0.0, 0.0);
    if let Some(uvc) = uv_curve {
        let p = uvc.evaluate_point(k, param_at_vertex)?;
        vertex_uv = Point2::new(p.x, p.y);
    }

    // get TestDist = 1/4 min_dimension(Face->UVdomain)
    let domain_size = uv_domain.size();
    let test_dist_uv = 0.25 * min_of(domain_size.x, domain_size.y);

    // locals for no UVTrimCurve inputs
    let mut checked_poles = false;
    // (not upstream): preserve the natural UV domain across candidate vertexuses once
    // fetched alongside `checked_poles`, so later singular vertexuses without UV trim
    // curves do not evaluate `eu1_uv` against an empty domain.
    let mut surf_domain = Extent2d::new();
    let mut closure: Option<Closure> = None;
    let mut singularities = SS_NONE;
    let mut vertex_point = Point3::new(0.0, 0.0, 0.0);
    let mut pole_points = [Vec3::UNDEF; 4];

    // for every Vertex->Vertexuse connected to this Face->UpwardFaceuse
    for &vu in &test_vu {
        // locals
        let vertex_zone_tol_3d = vertex::tolerance(b, v)?;

        // low work: Vertex is a loopVertexuse - all curves map to this sector
        if vertexuse::is_loop_vertexuse(b, vu)? {
            out.vertexuse = Some(vu);
            return Ok(out);
        }

        // else Vertexuse is an EdgeVertexuse - get Edgeuse and its locals for this vertex
        let eu1 = vertexuse::edgeuse(b, vu)?
            .ok_or_else(|| null("FindVertexSector: vertex use without edge use"))?;
        let e1 = b
            .edgeuse(eu1)?
            .edge
            .ok_or_else(|| null("FindVertexSector: edge use without edge"))?;
        let eu1_same = b.edgeuse(eu1)?.orientation == OrientType::Same;
        let e1_interval = b.edge(e1)?.interval;
        let eu1_param = if eu1_same {
            e1_interval.min()
        } else {
            e1_interval.max()
        };
        let has_uv_trim_curve = eu1::uv_trim_curve(b, eu1)?.0.is_some();
        let mut on_singularity = false;
        let mut missing_seam: Option<vertexuse::MissingSeam> = None;
        let mut sing_dir = SurfParamType::Unknown;
        let mut dist_uv = 0.0;
        let mut eu1_uv = Point2::new(0.0, 0.0);

        // get UVDist to 3DCurve->UVPoint
        if has_uv_trim_curve {
            // get pEU1EndPoint->SurfaceUVPoint at edgeuse start
            eu1_uv = eu_uv_at(k, b, eu1, 0.0, uv_space_okay)?;

            // get UVDist to 3DCurve->UVPoint
            dist_uv = if uv_curve.is_some() {
                vertex_uv.distance(eu1_uv)
            } else {
                0.0
            };

            // If uv dist is large, check for closed Edge in 3d, running from seam to seam.
            if dist_uv > test_dist_uv {
                let surface = face_surface(b, f)?;
                let tol = surface_zone_tol_3d(k, b, f, &surface)?;
                if surface.is_on_seam(k, eu1_uv, Some(tol))?.on_seam {
                    // Evaluate at other end of pEU1.
                    let eu1_uv2 = eu_uv_at(k, b, eu1, 1.0, uv_space_okay)?;
                    let dist_uv2 = if uv_curve.is_some() {
                        vertex_uv.distance(eu1_uv2)
                    } else {
                        0.0
                    };
                    if dist_uv2 < test_dist_uv {
                        eu1_uv = eu1_uv2;
                        dist_uv = dist_uv2;
                    }
                }
            }

            // remember when Surface is singular at pEU1EndPoint->SurfaceUVPOINT. Not
            // upstream (#32208): only where the vertex is at a pole, within the larger of
            // the zone tolerance (the one the branch below compares pole distances with)
            // and its own tolerance (`within_a_pole`); a vertex beside the pole has its
            // own sectors.
            let surface = face_surface(b, f)?;
            (on_singularity, sing_dir) = surface_is_singularity(k, b, f, &surface, eu1_uv)?;
            // (a point singular in no direction failed its evaluations and stays singular)
            if on_singularity && sing_dir != SurfParamType::Neither {
                if !checked_poles {
                    checked_poles = true;
                    (singularities, pole_points) = surface_singularities(k, b, f, &surface)?;
                    vertex_point = vertex::point(b, v)?;
                    surf_domain = surface.natural_uv_domain_with_nurb(k)?;
                }
                let tol = max_of(zone_tol_3d, vertex_zone_tol_3d);
                if !within_a_pole(vertex_point, singularities, &pole_points, tol) {
                    on_singularity = false;
                    sing_dir = SurfParamType::Neither;
                }
            }
            if on_singularity {
                out.possible_problem = true;
                out.problem = ClassifyProblem::VertexOnSingularity;
            }

            // look for broken Brep condition - sector includes a missing Seam; defer when
            // provably side-effect- and error-free so non-seam/in-tolerance sectors avoid
            // `compute_uv_sector`.
            if !can_defer_missing_seam(k, b, f, v, eu1, e1, eu1_param, uv_space_okay) {
                missing_seam = Some(vertexuse::is_sector_missing_seam(k, b, vu, uv_space_okay)?);
            }
        } else {
            // just find bIsOnSingularity and bIsOnSeam with 3d checks
            let mut min_pole_dist_sq = BIG_DOUBLE;
            let surface = face_surface(b, f)?;

            // just once - get pole and vertex positions
            if !checked_poles {
                checked_poles = true;
                (singularities, pole_points) = surface_singularities(k, b, f, &surface)?;
                vertex_point = vertex::point(b, v)?;
                surf_domain = surface.natural_uv_domain_with_nurb(k)?;
            }

            // just once - get closed status
            if closure.is_none() {
                closure = Some(closure_of(k, &surface, &uv_domain)?);
            }

            // When the surface has poles - get 3d dist to poles
            let pole_sides = [
                (SS_UMIN, 0usize, 0.0, 0.5),
                (SS_VMIN, 1, 0.5, 0.0),
                (SS_UMAX, 2, 1.0, 0.5),
                (SS_VMAX, 3, 0.5, 1.0),
            ];
            for (side, i, nu, nv) in pole_sides {
                if singularities & side != 0 {
                    let pole = pole_points.get(i).copied().unwrap_or(Vec3::UNDEF);
                    let dist_sq = pole.distance_squared(vertex_point);
                    if min_pole_dist_sq > dist_sq {
                        min_pole_dist_sq = dist_sq;
                    }
                    eu1_uv = surf_domain.evaluate(nu, nv);
                }
            }

            // when 3dPoint is at pole
            if min_pole_dist_sq < zone_tol_3d * zone_tol_3d {
                on_singularity = true;
                out.possible_problem = true;
                out.problem = ClassifyProblem::VertexOnSingularity;
            }

            // when surface has seam - check point/Seam distance
            let c = closure
                .as_ref()
                .ok_or_else(|| null("FindVertexSector: closure state"))?;
            let xsect_tol_3d = tol::xsect_tol_3d_from_zones(k, zone_tol_3d, vertex_zone_tol_3d);
            let mut dist_u = 0.0;
            let mut dist_v = 0.0;
            if c.closed_u {
                dist_u = seam_distance(k, c.seam_u.as_ref(), vertex_point, xsect_tol_3d, dist_u)?;
            }
            if c.closed_v {
                dist_v = seam_distance(k, c.seam_v.as_ref(), vertex_point, xsect_tol_3d, dist_v)?;
            }
            let _ = (dist_u, dist_v);
        } // end find bIsOnSingularity with 3d checks

        // get this loop's Edgeuse->neighbor and its param for this vertex
        let eu_cw = eu1::cw_edgeuse(b, eu1)?
            .ok_or_else(|| null("FindVertexSector: edge use without CW edge use"))?;
        let e_cw = b
            .edgeuse(eu_cw)?
            .edge
            .ok_or_else(|| null("FindVertexSector: CW edge use without edge"))?;
        let e_cw_interval = b.edge(e_cw)?.interval;
        let (eu_cw_param, eu_cw_t) = if b.edgeuse(eu_cw)?.orientation == OrientType::Same {
            (e_cw_interval.max(), 1.0)
        } else {
            (e_cw_interval.min(), 0.0)
        };
        // the neighbour's UV point (status ignored; only the debug drawing reads it)
        match eu3::normalized_evaluate(k, b, eu_cw, eu_cw_t, true, false, uv_space_okay) {
            Err(e) if must_propagate(&e) => return Err(e),
            _ => {}
        }

        // low work: vertex is a strut VertexUse - all curves map to this sector
        if eu1::radial(b, eu1)? == Some(eu_cw) {
            out.vertexuse = Some(vu);
            return Ok(out);
        }

        // when the 3DCurve and the vertexuse->Edgeuse both have UVTrimCurves
        if has_uv_trim_curve && uv_curve.is_some() {
            // skip vertices with different UVValues (they will only be face boundaries)
            // except for UV Values considered the same on Singular surfaces
            if uv_domain.is_point_on_boundary(eu1_uv, EFF_ZERO_SQRT).0
                && dist_uv > test_dist_uv
                && (!on_singularity
                    || (sing_dir == SurfParamType::V
                        && (vertex_uv.x - eu1_uv.x).abs() > 100.0 * EFF_ZERO_SQRT)
                    || (sing_dir == SurfParamType::U
                        && (vertex_uv.y - eu1_uv.y).abs() > 100.0 * EFF_ZERO_SQRT))
            {
                let m = match missing_seam {
                    Some(m) => m,
                    None => vertexuse::is_sector_missing_seam(k, b, vu, uv_space_okay)?,
                };
                if !m.missing || (!m.u && !m.v) {
                    continue;
                }
            }
        } else if test_vu.len() > 1 {
            // skip vertex uses whose edgeuse normalXbinormal planes do not contain the
            // 3dCurve tangent
            if closure.is_none() {
                let surface = face_surface(b, f)?;
                closure = Some(closure_of(k, &surface, &uv_domain)?);
            }
            let c = closure
                .as_ref()
                .ok_or_else(|| null("FindVertexSector: closure state"))?;

            // When the face has seams, it is possible to look at a vertexuse on another part
            // of the seam; skip vertexuses whose edgeuse tangent-binormal plane does not
            // contain the 3D curve tangent. At a surface singularity such as a cone apex
            // (`on_singularity`), there is no single tangent plane across azimuths — each
            // generatrix has its own surface normal — so let `sector_classify_curve_on`
            // classify the sector via its singularity projection instead.
            if (c.closed_u || c.closed_v) && !on_singularity {
                // get associated edgeuse/face plane orientation in the tangent and binormal vectors
                let bn = eu3::evaluate_binormal(
                    k,
                    b,
                    eu1,
                    eu1_param,
                    !uv_space_okay,
                    &BinormalOptions::default(),
                )?;

                // get the curve tangent at the vertex parameter (status ignored upstream,
                // which then reads the tangent uninitialised)
                let pv = match curve.evaluate(k, param_at_vertex, 1, true, true) {
                    Ok(pv) => pv,
                    Err(e) if must_propagate(&e) => return Err(e),
                    Err(_) => {
                        return Err(null("FindVertexSector: curve tangent left uninitialised"));
                    }
                };
                let tangent = pv
                    .get(1)
                    .copied()
                    .ok_or_else(|| null("FindVertexSector: curve tangent left uninitialised"))?;

                // check the angle between the edgeuse/face plane and the curve tangent
                let normal = bn.tangent.cross(bn.binormal);

                // skip vertexuses associated with edgeuse/face planes that do not contain the 3dCurve tangent
                if !tangent.is_perpendicular_to(normal, 2.0) {
                    continue;
                }
            }
        }

        // find out if the curve is in or out of this face sector
        let (inside_face, my_problem, classify_problem) = sector_classify_curve_on(
            k,
            b,
            f,
            eu1,
            eu1_param,
            vertex_zone_tol_3d,
            eu_cw,
            eu_cw_param,
            vertex_zone_tol_3d,
            curve,
            &ivl,
            orientation,
            zone_tol_3d,
            on_singularity,
            eu1_uv,
            uv_space_okay,
        )?;

        // Pass on SectorClassifyCurveOn problem classification status
        if my_problem {
            out.possible_problem = true;
            out.problem = classify_problem;
        }

        if inside_face {
            // Yes we found the correct sector
            out.vertexuse = Some(vu);
            return Ok(out);
        }
    } // end iter every Vertexuse

    // If make it to here no valid sector found.
    Ok(out)
}

/// Whether `curve.evaluate(k, t, 1, true, true)` is proven to succeed without returning an
/// error (such as a missing NURB, degenerate knot vector, or cancellation).
fn curve_tangent_evaluable(k: &Kernel, curve: &Curve, t: f64) -> bool {
    match curve.kind() {
        crate::curve::curve::CurveKind::Line(_) => k.check_cancelled(OP).is_ok(),
        crate::curve::curve::CurveKind::BSpline(_) | crate::curve::curve::CurveKind::Ellipse(_) => {
            let mut out = [Vec3::UNDEF; 2];
            curve.evaluate_into(k, t, true, true, &mut out).is_ok()
        }
        _ => false,
    }
}

/// Whether `vertexuse::is_sector_missing_seam` in [`find_vertex_sector`] can be deferred
/// until its result is actually read at the boundary-skip guard without omitting any error
/// (such as a missing NURB during 3D tangent evaluation before a strut return) or lazy UV
/// trim / surface-cache creation.
#[allow(clippy::too_many_arguments)]
fn can_defer_missing_seam(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    v: VertexId,
    eu1: EdgeuseId,
    e1: EdgeId,
    eu1_param: f64,
    uv_space_okay: bool,
) -> bool {
    let Ok(eu1_rec) = b.edgeuse(eu1) else {
        return false;
    };
    if !matches!(
        eu1_rec.owner,
        crate::topology::EdgeuseOwner::Loopuse(Some(_))
    ) {
        return false;
    }
    let Some(eu_cw) = eu1_rec.cw else {
        return false;
    };
    // Never defer at a strut corner, which returns before the deferred seam check runs.
    if eu1::radial(b, eu1).ok().flatten() == Some(eu_cw) {
        return false;
    }
    if eu1::corner_mate_edgeuse(b, eu1, Some(v)).ok().flatten() != Some(eu_cw) {
        return false;
    }
    // Restrict deferral to planar faces: planes have no seams, poles, or flat corners and
    // project points in closed form without mutating a surface cache.
    if !b
        .face(f)
        .ok()
        .and_then(|fr| fr.surface.as_ref())
        .is_some_and(|s| matches!(s.kind(), crate::surface::surface::SurfaceKind::Plane(_)))
    {
        return false;
    }
    let Ok(cw_rec) = b.edgeuse(eu_cw) else {
        return false;
    };
    let Some(e_cw) = cw_rec.edge else {
        return false;
    };
    let (Ok(e1_rec), Ok(e_cw_rec)) = (b.edge(e1), b.edge(e_cw)) else {
        return false;
    };
    let (Some(c1), Some(c_cw)) = (e1_rec.curve.as_ref(), e_cw_rec.curve.as_ref()) else {
        return false;
    };
    let eu_cw_param = if cw_rec.orientation == OrientType::Same {
        e_cw_rec.interval.max()
    } else {
        e_cw_rec.interval.min()
    };
    if !curve_tangent_evaluable(k, c1, eu1_param) || !curve_tangent_evaluable(k, c_cw, eu_cw_param)
    {
        return false;
    }
    let Ok(Some(cw_mate)) = eu1::mate(b, eu_cw) else {
        return false;
    };
    let Ok(cw_mate_rec) = b.edgeuse(cw_mate) else {
        return false;
    };
    if cw_mate_rec.vertexuse.is_none() {
        return false;
    }
    if !uv_space_okay {
        return true;
    }
    let trim_ok = |eu: EdgeuseId| {
        eu3::existing_uv_trim_curve(b, eu, false)
            .ok()
            .flatten()
            .is_some_and(|f| f.status.is_ok())
    };
    trim_ok(eu1) && trim_ok(eu_cw) && cw_mate_rec.cw.is_some_and(trim_ok)
}

// ---- seam check ------------------------------------------------------------------------

/// Indices of the U seam curve's and its UV curve's temporary handles
/// ([`ClassObject::temporary`]).
const SEAM_U_TEMPS: (usize, usize) = (0, 1);
/// Indices of the V seam curve's and its UV curve's temporary handles.
const SEAM_V_TEMPS: (usize, usize) = (2, 3);

/// The caller's classification objects with the seam curve `HasSeamProblem` builds
/// (and its UV curve) as temporary curves.
struct WithSeam<'a, R, O> {
    inner: R,
    seam: Option<(O, &'a Curve)>,
    seam_uv: Option<(O, &'a Curve)>,
    /// Not upstream: the seam's ruling ([`Surface::seam_ruling`]), which the edge
    /// intersection takes in the seam's place ([`ClassGeometry::intersect_curve`]).
    seam_ruling: Option<&'a Curve>,
}

impl<R: core::ops::Deref, O: ClassObject> ClassGeometry<O> for WithSeam<'_, R, O>
where
    R::Target: ClassGeometry<O>,
{
    fn curve(&self, o: O) -> Option<&Curve> {
        for (h, c) in [self.seam, self.seam_uv].into_iter().flatten() {
            if h == o {
                return Some(c);
            }
        }
        self.inner.curve(o)
    }
    fn intersect_curve(&self, o: O) -> Option<&Curve> {
        match (self.seam, self.seam_ruling) {
            (Some((h, _)), Some(ruling)) if h == o => Some(ruling),
            _ => self.inner.intersect_curve(o),
        }
    }
    fn surface(&self, o: O) -> Option<&Surface> {
        self.inner.surface(o)
    }
    fn volume(&self, o: O) -> Option<&Volume> {
        self.inner.volume(o)
    }
    fn point(&self, o: O) -> Option<Point3> {
        self.inner.point(o)
    }
    fn classification_vertex_point(&self, vertex: O) -> Option<Point3> {
        self.inner.classification_vertex_point(vertex)
    }
    fn topology_zone_tol_3d(&self, object: O) -> Option<f64> {
        self.inner.topology_zone_tol_3d(object)
    }
    fn vertex_face_gap(&self, vertex: O, surface: &Surface, face: Option<O>) -> Option<f64> {
        self.inner.vertex_face_gap(vertex, surface, face)
    }
    fn topology_entity(&self, object: O) -> Option<(&Brep, EntityRef)> {
        self.inner.topology_entity(object)
    }
    fn topology_handle(&self, entity: EntityRef) -> Option<O> {
        self.inner.topology_handle(entity)
    }
    fn topology_handle_in(&self, brep: &Brep, entity: EntityRef) -> Option<O> {
        self.inner.topology_handle_in(brep, entity)
    }
    fn owner_of(&self, owner: ObjectRef) -> Option<ObjectRef> {
        self.inner.owner_of(owner)
    }
}

impl<R: core::ops::Deref, O: ClassObject> CurveOnClassifyObjects<O> for WithSeam<'_, R, O>
where
    R::Target: CurveOnClassifyObjects<O>,
{
    fn face(&self, f: FaceId) -> O {
        self.inner.face(f)
    }
    fn vertex(&self, v: VertexId) -> O {
        self.inner.vertex(v)
    }
    fn edge(&self, e: EdgeId) -> O {
        self.inner.edge(e)
    }
    fn vertexuse(&self, vu: VertexuseId) -> O {
        self.inner.vertexuse(vu)
    }
    fn edgeuse(&self, eu: EdgeuseId) -> O {
        self.inner.edgeuse(eu)
    }
    fn edge_curve(&self, e: EdgeId) -> O {
        self.inner.edge_curve(e)
    }
    fn trim_curve(&self, eu: EdgeuseId) -> O {
        self.inner.trim_curve(eu)
    }
    fn face_surface(&self, f: FaceId) -> Option<O> {
        self.inner.face_surface(f)
    }
    fn loop_id(&self, tgt_loop: O) -> Option<LoopId> {
        self.inner.loop_id(tgt_loop)
    }
    fn direct_brep_boundary(&self) -> bool {
        self.inner.direct_brep_boundary()
    }
}

impl<R: core::ops::DerefMut, O: ClassObject> ClassGeometryMut<O> for WithSeam<'_, R, O>
where
    R::Target: ClassGeometryMut<O>,
{
    fn curve_mut(&mut self, o: O) -> Option<&mut Curve> {
        if [self.seam, self.seam_uv]
            .into_iter()
            .flatten()
            .any(|(h, _)| h == o)
        {
            // the seam curves are the classification's own (not edited)
            return None;
        }
        self.inner.curve_mut(o)
    }
    fn topology_entity_mut(&mut self, o: O) -> Option<(&mut Brep, EntityRef)> {
        self.inner.topology_entity_mut(o)
    }
}

impl<R: core::ops::Deref, O> FaceBrep for WithSeam<'_, R, O>
where
    R::Target: FaceBrep,
{
    fn brep(&self) -> &Brep {
        self.inner.brep()
    }
}

impl<R: core::ops::DerefMut, O: ClassObject> CurveOnClassifyBrep<O> for WithSeam<'_, R, O>
where
    R::Target: CurveOnClassifyBrep<O>,
{
    fn brep_mut(&mut self) -> &mut Brep {
        self.inner.brep_mut()
    }
    fn classify_surface(&self, f: FaceId) -> Result<Option<&Surface>> {
        self.inner.classify_surface(f)
    }
    fn keeps_made_trim(&self, eu: EdgeuseId) -> Result<bool> {
        self.inner.keeps_made_trim(eu)
    }
}

impl<R: core::ops::DerefMut, O: ClassObject> MergeIntervalBrep<O> for WithSeam<'_, R, O>
where
    R::Target: MergeIntervalBrep<O>,
{
    fn merge_context(&mut self, object: O) -> Option<MergeContext<'_, O>> {
        self.inner.merge_context(object)
    }
    fn merge_context_with_curve_identity(
        &mut self,
        object: O,
    ) -> Option<crate::intersect::curve_class::p6::MergeContextWithIdentity<'_, O>> {
        self.inner.merge_context_with_curve_identity(object)
    }
    fn growth_is_bounded(&self) -> bool {
        self.inner.growth_is_bounded()
    }
}

/// `pCrvClass->MergeIntervals(&faces, &edges, &vertices, this)` of
/// `SmFace::SplitAtSeam` on face `f`'s own B-rep ([`BrepSeamObjects::for_merge`]), for
/// the `dir` seam classification [`has_seam_problem`] made: the merge's status with its
/// partial output ([`CurveClassification::merge_intervals_mut`]). `vertices_only` is
/// upstream's `bMergeVerticesOnly` (`FALSE` in `SplitAtSeam`, `TRUE` in
/// `SmHealData::Fix_SplitEdgesAtSeam`); the merge's edits are notified through `notify`
/// when given ([`BrepSeamObjects::for_merge_notified`]).
///
/// Upstream's classification owns its seam curve; the port's names it with a
/// temporary handle ([`ClassObject::temporary`]), so the seam curve and its UV curve
/// are rebuilt here from the face's surface exactly as [`has_seam_problem`] builds
/// them (`CreateSeamCurve(dir, TRUE)`). A surface that makes no seam curve leaves the
/// temporaries unresolved (an invalid-input error of the merge).
///
/// # Errors
///
/// Those of [`BrepSeamObjects::for_merge`] (the merge's own failures come back as the
/// inner result).
pub(crate) fn merge_seam_intervals<O: LoopObject>(
    k: &mut Kernel,
    b: &mut Brep,
    notify: Option<&mut edge::NotifyEnv<'_>>,
    f: FaceId,
    dir: SurfParamType,
    c: &mut CurveClassification<O>,
    vertices_only: bool,
) -> Result<core::result::Result<MergedTopology<O>, PartialMergeError<O>>> {
    // (a failure to rebuild the seam leaves it unresolved, as above)
    let seam = match b.face(f)?.surface.as_ref() {
        Some(s) => s.create_seam_curve(k, dir, true).ok().flatten(),
        None => None,
    };
    let seam = seam.map(|s| (s.uv_curve().clone(), Curve::from(s)));
    let (ci, ui) = if dir == SurfParamType::V {
        SEAM_V_TEMPS
    } else {
        SEAM_U_TEMPS
    };
    let mut inner = match notify {
        Some(n) => BrepSeamObjects::for_merge_notified(
            b,
            f,
            edge::NotifyEnv {
                records: &mut *n.records,
                attributes: &mut *n.attributes,
                context: n.context.as_deref_mut(),
                key_of: n.key_of,
            },
        )?,
        None => BrepSeamObjects::for_merge(b, f)?,
    };
    let mut objects = WithSeam {
        inner: &mut inner,
        seam: seam
            .as_ref()
            .and_then(|(_, c)| O::temporary(ci, ClassObjectKind::Curve).map(|h| (h, c))),
        seam_uv: seam
            .as_ref()
            .and_then(|(uv, _)| O::temporary(ui, ClassObjectKind::Curve).map(|h| (h, uv))),
        seam_ruling: None,
    };
    Ok(c.merge_intervals_mut_with_partial(k, &mut objects, vertices_only))
}

/// The inputs of [`has_seam_problem`] after the face (`HasSeamProblem`'s optional
/// arguments).
pub struct HasSeamProblemOptions<'a, O: LoopObject> {
    /// `bOuterLoopOnly`: only classify against the outer loop (upstream default
    /// `FALSE`).
    pub outer_loop_only: bool,
    /// `pOptPeriodicU`: known U periodicity, `None` to test.
    pub periodic_u: Option<bool>,
    /// `pOptPeriodicV`: known V periodicity, `None` to test.
    pub periodic_v: Option<bool>,
    /// `pOptFaceProps`: pre-cached face properties (stage 2), `None` for a local set.
    pub face_props: Option<&'a mut FaceProps<O>>,
}

impl<O: LoopObject> Default for HasSeamProblemOptions<'_, O> {
    fn default() -> Self {
        Self {
            outer_loop_only: false,
            periodic_u: None,
            periodic_v: None,
            face_props: None,
        }
    }
}

/// What [`has_seam_problem`] found.
#[derive(Debug, Clone)]
pub struct SeamCheck<O> {
    /// The return value: a seam is crossed or missing.
    pub has_problem: bool,
    /// `rCrvClassU`: the U seam (constant `u`) against the face.
    pub class_u: CurveClassification<O>,
    /// `rCrvClassV`: the V seam against the face.
    pub class_v: CurveClassification<O>,
    /// `reCrossedSeam`, `reMissingSeam`, `reNearMissSeam`.
    pub problem: SeamProblem,
    /// The curves `class_u`'s temporaries 0 and 1 name (upstream's classification owns
    /// its seam curve); `None` when the U seam was not classified here.
    pub seam_u: Option<SeamCurves>,
    /// The curves `class_v`'s temporaries 2 and 3 name.
    pub seam_v: Option<SeamCurves>,
}

/// A seam curve [`has_seam_problem`] classified, and its UV curve.
#[derive(Debug, Clone)]
pub struct SeamCurves {
    /// The seam curve on the surface (`m_cpCurve`).
    pub curve: Curve,
    /// Its UV curve (`m_cpUVCurve1`).
    pub uv_curve: Curve,
}

/// `SmCurveClassification::GetLoopCrossings(loops, props, &counts,
/// &props->m_sRawTouchList<dir>, &props->m_sDoneTouchList<dir>)` (status ignored; the
/// counts are unused).
fn get_loop_crossings<O: LoopObject, G: ClassGeometry<O>>(
    k: &Kernel,
    geometry: &G,
    class: &CurveClassification<O>,
    loops: &[LoopId],
    props: &mut FaceProps<O>,
    dir: SurfParamType,
) -> Result<()> {
    let handles: Vec<O> = loops.iter().map(|&l| O::from_loop(l)).collect();
    let (raw, done) = match class.get_loop_crossings(k, geometry, &handles, Some(props)) {
        Ok(c) => (c.raw_touches, c.done_touches),
        Err(e) if must_propagate(&e) => return Err(e),
        Err(_) => (Vec::new(), Vec::new()),
    };
    if dir == SurfParamType::U {
        props.raw_touch_list_u = raw;
        props.done_touch_list_u = done;
    } else {
        props.raw_touch_list_v = raw;
        props.done_touch_list_v = done;
    }
    Ok(())
}

/// `SM_SP_BOTH` / `U` / `V` / `NEITHER` of two flags.
const fn sp_of(u: bool, v: bool) -> SurfParamType {
    match (u, v) {
        (true, true) => SurfParamType::Both,
        (true, false) => SurfParamType::U,
        (false, true) => SurfParamType::V,
        (false, false) => SurfParamType::Neither,
    }
}

/// Whether a classification is one interval with every point class unknown.
fn no_xsect<O: ClassObject>(c: &CurveClassification<O>) -> Result<bool> {
    if c.size() != 1 {
        return Ok(false);
    }
    let i = c.at(0)?;
    Ok(i.start.point_class() == PointClassType::Unknown
        && i.mid.point_class() == PointClassType::Unknown
        && i.end.point_class() == PointClassType::Unknown)
}

/// Marks the single interval of `c` as inside face `face` (`SetClassObject(SM_PC_FACE,
/// this)` at its start, middle and end).
fn mark_in_face<O: ClassObject>(c: &mut CurveClassification<O>, face: O) -> Result<()> {
    let i = c.at_mut(0)?;
    i.start.set_class_object(PointClassType::Face, Some(face));
    i.mid.set_class_object(PointClassType::Face, Some(face));
    i.end.set_class_object(PointClassType::Face, Some(face));
    Ok(())
}

/// The seam classification of one direction: the seam curve classified against the
/// face, the touch lists filled, false seam edge end classifications cleared;
/// `(classification, crossed, missing, near_miss, curves, boundary_touches)`.
#[allow(clippy::too_many_arguments)]
fn classify_seam<O: LoopObject, M: CurveOnClassifyBrep<O>>(
    k: &Kernel,
    f: FaceId,
    objects: &mut M,
    dir: SurfParamType,
    periodic: bool,
    surface_zone_tol_3d: f64,
    outer_loop_only: bool,
    loops: &[LoopId],
    props: &mut FaceProps<O>,
    touches_read: bool,
) -> Result<(CurveClassification<O>, bool, bool, bool, SeamCurves, bool)> {
    profile_scope!(k, "topology::face::classify_seam");
    // Build SeamConst curve, and its ruling on a cone (`Surface::seam_ruling`)
    let surface = objects
        .classify_surface(f)?
        .ok_or_else(|| null("HasSeamProblem: face without surface"))?;
    let seam = surface
        .create_seam_curve(k, dir, periodic)?
        .ok_or_else(|| null("HasSeamProblem: periodic surface without seam curve"))?;
    let ruling = surface.seam_ruling(k, dir, &seam)?;
    let seam_uv = seam.uv_curve().clone();
    let interval = seam.natural_interval();
    let seam = Curve::from(seam);
    let temp = |i: usize| -> Result<O> {
        O::temporary(i, ClassObjectKind::Curve).ok_or_else(|| {
            null("HasSeamProblem: classification handles cannot name the seam curve")
        })
    };
    let (ci, ui) = if dir == SurfParamType::V {
        SEAM_V_TEMPS
    } else {
        SEAM_U_TEMPS
    };
    let (seam_h, seam_uv_h) = (temp(ci)?, temp(ui)?);
    let mut objects = WithSeam {
        inner: objects,
        seam: Some((seam_h, &seam)),
        seam_uv: Some((seam_uv_h, &seam_uv)),
        seam_ruling: ruling.as_ref(),
    };

    // build Seam classification object (owning the curve, edge not modified)
    let mut class =
        CurveClassification::with_curve_interval(k, seam_h, interval, surface_zone_tol_3d);
    class.set_uv_curve1(Some(seam_uv_h));
    class.set_surface1(objects.face_surface(f));
    class.set_is_curve_owned(true);

    // inform the public - DoingSeams - user requested OuterSeamOnly value
    class.set_tgt_loops_only(outer_loop_only);
    class.set_ok_to_set_tolerance(false);
    // not upstream: the seam curve itself is checked against the face's edges within both
    // tolerances, as upstream does (docs/booleans.md, "Seams and poles")
    class.set_source_reach(crate::intersect::curve_class::p1::SourceReach::Boundary);

    // classify the SeamCurve3d against this face (status ignored)
    match curve_on_classify_mut(k, f, &mut objects, false, &mut class, true, false, false) {
        Err(e) if must_propagate(&e) => return Err(e),
        _ => {}
    }

    // How many times is the Seam crossed by loop (the touch lists, for a reader of them:
    // `has_seam_problem_mut`'s `touches_read`)
    if touches_read {
        profile_scope!(k, "topology::face::seam_loop_crossings");
        get_loop_crossings(k, &objects, &class, loops, props, dir)?;
    }

    let mut boundary = None;
    let mut checked = Vec::new();
    let mut excludes = |edge| -> Result<bool> {
        if let Some((_, excluded)) = checked.iter().find(|(e, _)| *e == edge) {
            return Ok(*excluded);
        }
        // Build the geometric certificate only when an edge witness needs it.
        // The outer option also remembers an unsupported surface's None result.
        if boundary.is_none() {
            boundary = Some(seam_boundary(k, f, dir, &objects)?);
        }
        let excluded = match boundary.as_ref().and_then(Option::as_ref) {
            Some(boundary) => boundary.excludes(k, f, &objects, edge)?,
            None => false,
        };
        checked.push((edge, excluded));
        Ok(excluded)
    };
    let raw_touches = if dir == SurfParamType::U {
        &props.raw_touch_list_u
    } else {
        &props.raw_touch_list_v
    };
    // Review can clear endpoint classifications. Read each raw touch's original
    // edge witness first, using the same verdict as the crossing check below.
    let touches_boundary = touches_seam_boundary(&objects, &class, raw_touches, &mut excludes)?;

    // Find and Fix False SeamEdge EndPoint Classifications (status ignored)
    match review_start_and_stop_on_seam_crv_classifies(k, &objects, &mut class) {
        Err(e) if must_propagate(&e) => return Err(e),
        _ => {}
    }

    // analyze the classification for problems (Crossing or Missing)
    let crossed = class.is_crossed_by_edge_unless(&objects, &mut excludes)?;
    let missing = class.is_crossing_face(Some(objects.face(f))); // segments in Face but not on an Edge
    let near_miss = class.has_near_misses(k, &objects, false)?;
    let curves = SeamCurves {
        curve: seam,
        uv_curve: seam_uv,
    };
    Ok((class, crossed, missing, near_miss, curves, touches_boundary))
}

/// The two parameter-domain sides representing one periodic seam.
struct SeamBoundary {
    lines: [Curve; 2],
    fixed: [f64; 2],
    direction: SurfParamType,
    span: (f64, f64),
}

impl SeamBoundary {
    /// A represented seam is not a crossing of the material boundary. Otherwise,
    /// every edge-use trim on this face must be proved clear of both seam sides.
    fn excludes<O: LoopObject, M: CurveOnClassifyBrep<O>>(
        &self,
        k: &Kernel,
        f: FaceId,
        objects: &M,
        edge: Option<O>,
    ) -> Result<bool> {
        let Some((b, EntityRef::Edge(e))) = edge.and_then(|e| objects.topology_entity(e)) else {
            return Ok(false);
        };
        let represented_seam = edge::face_on_both_sides(b, e, f)?;
        let interval = b.edge(e)?.interval;
        let (mut all_seam, mut all_disjoint) = (represented_seam, true);
        let mut saw_use = false;
        for &eu in &b.edge(e)?.edgeuses {
            if eu1::face(b, eu)? != Some(f) {
                continue;
            }
            let (Some(trim), Some(holder)) = eu1::uv_trim_curve(b, eu)? else {
                return Ok(false);
            };
            // A mate shares a trim only when it belongs to this same face.
            if eu1::face(b, holder)? != Some(f) {
                return Ok(false);
            }
            saw_use = true;
            let on_seam = self
                .fixed
                .iter()
                .any(|&fixed| trim_on_seam(trim, self.direction, fixed));
            all_seam &= on_seam;
            if all_disjoint {
                all_disjoint = !on_seam && self.separates_trim(k, trim, interval)?;
            }
            if !all_seam && !all_disjoint {
                return Ok(false);
            }
        }
        Ok(saw_use && (all_seam || all_disjoint))
    }

    fn separates_trim(&self, k: &Kernel, trim: &Curve, interval: Extent1d) -> Result<bool> {
        let Some(trim) = uv_trim_in_xy(trim)? else {
            return Ok(false);
        };
        let Some(points) = trim.piece_hull_points(&interval) else {
            return Ok(false);
        };
        // Both finite seam segments must cover the entire varying coordinate.
        // Their endpoint enclosures give an inward bound on that covered span.
        let within = !points.is_empty()
            && points.iter().all(|&(p, error)| {
                let value = varying_coordinate(p, self.direction);
                value.is_finite()
                    && error.is_finite()
                    && error >= 0.0
                    && crate::geom::certified::next_down(value - error) >= self.span.0
                    && crate::geom::certified::next_up(value + error) <= self.span.1
            });
        if !within {
            return Ok(false);
        }
        for line in &self.lines {
            if !line.proved_disjoint(k, line.natural_interval(), &trim, interval)? {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

/// Embed the UV definition as (u,v,0). In particular, a 2D native spline stores
/// NOZ, not zero, in its homogeneous z coordinate. Changing only that coordinate
/// preserves its exact x,y map, knots and weights; no projected fit is involved.
fn uv_trim_in_xy(trim: &Curve) -> Result<Option<Curve>> {
    if let crate::curve::curve::CurveKind::Line(line) = trim.kind() {
        let mut line = line.clone_exact_bounded();
        line.convert_to_2d()?;
        line.convert_to_3d()?;
        return Ok(Some(Curve::from(line)));
    }
    let Some(base) = trim.b_spline_base().filter(|base| base.gw_nurb().is_some()) else {
        return Ok(None);
    };
    let mut base = base.clone_exact();
    base.convert_to_3d()?;
    Ok(Some(Curve::from(base)))
}

fn varying_coordinate(point: Point3, direction: SurfParamType) -> f64 {
    if direction == SurfParamType::U {
        point.y
    } else {
        point.x
    }
}

/// An inward enclosure of the varying span covered by both seam lines. A trim
/// inside it cannot miss a finite segment while crossing its infinite seam line.
fn covered_seam_span(lines: &[Curve; 2], direction: SurfParamType) -> Option<(f64, f64)> {
    use crate::geom::certified::{next_down, next_up};

    let mut span = (f64::NEG_INFINITY, f64::INFINITY);
    for line in lines {
        let ends = line.piece_hull_points(&line.natural_interval())?;
        let (a, ea) = *ends.first()?;
        let (b, eb) = *ends.last()?;
        let lo = next_up(varying_coordinate(a, direction) + ea);
        let hi = next_down(varying_coordinate(b, direction) - eb);
        if !(ea.is_finite()
            && ea >= 0.0
            && eb.is_finite()
            && eb >= 0.0
            && lo.is_finite()
            && hi.is_finite()
            && lo < hi)
        {
            return None;
        }
        span = (span.0.max(lo), span.1.min(hi));
    }
    (span.0 < span.1).then_some(span)
}

/// Whole-curve identity in parameter space. A line has a constant coordinate;
/// every homogeneous control coefficient of a rational trim satisfies X = c W
/// (or Y = c W). Expansion arithmetic proves the equality without rounding it.
fn trim_on_seam(trim: &Curve, direction: SurfParamType, fixed: f64) -> bool {
    let axis = usize::from(direction != SurfParamType::U);
    trim_has_constant_coordinate(trim, axis, fixed)
}

fn trim_has_constant_coordinate(trim: &Curve, axis: usize, fixed: f64) -> bool {
    use crate::geom::expansion;
    use crate::nurbs::math::NOW;

    let interval = trim.natural_interval();
    if !(interval.min().is_finite()
        && interval.max().is_finite()
        && interval.length().is_finite()
        && interval.min() < interval.max())
    {
        return false;
    }
    let coordinate = |p: Point3| p.component(axis);
    if let crate::curve::curve::CurveKind::Line(line) = trim.kind() {
        let canonical = line.canonical_unit();
        let step = line.step_interval();
        return step.min().is_finite()
            && step.max().is_finite()
            && step.length().is_finite()
            && canonical.scale.is_finite()
            && canonical.point.x.is_finite()
            && canonical.point.y.is_finite()
            && canonical.vector.x.is_finite()
            && canonical.vector.y.is_finite()
            && coordinate(canonical.point) == fixed
            && coordinate(canonical.vector) == 0.0;
    }
    let Some(net) = trim.b_spline_base().and_then(|base| base.gw_nurb()) else {
        return false;
    };
    if net.counts_are_valid().is_err()
        || net.cpts().len() <= net.degree()
        || crate::nurbs::nurbs_crv::nonempty_spans(net.knots(), net.degree(), net.n()).is_none()
    {
        return false;
    }
    net.cpts().iter().all(|p| {
        let weight = if p.w == NOW { 1.0 } else { p.w };
        let value = coordinate(Point3::new(p.x, p.y, p.z));
        weight.is_finite()
            && weight > 0.0
            && p.x.is_finite()
            && p.y.is_finite()
            && expansion::product(fixed, weight)
                .is_some_and(|product| expansion::is_zero(&expansion::sub(&[value], &product)))
    })
}

/// Exact parameter-domain seam geometry. Unsupported definitions provide no
/// exclusion certificate; the existing crossing classification is retained.
fn seam_boundary<O: LoopObject, M: CurveOnClassifyBrep<O>>(
    k: &Kernel,
    f: FaceId,
    direction: SurfParamType,
    objects: &M,
) -> Result<Option<SeamBoundary>> {
    let Some(surface) = objects.classify_surface(f)? else {
        return Ok(None);
    };
    if surface.procedural_definition().is_some() {
        return Ok(None);
    }
    let Some(native) = crate::surface::surface::exact_pieces::exact_nurbs_surface(k, surface)?
    else {
        return Ok(None);
    };
    if native.is_out_of_bounds_enabled() {
        return Ok(None);
    }
    let Some(net) = native.gw_nurb() else {
        return Ok(None);
    };
    let (p, q) = net.degrees();
    if !(crate::nurbs::nurbs_crv::is_clamped(net.u_knots(), p)
        && crate::nurbs::nurbs_crv::is_clamped(net.v_knots(), q))
    {
        return Ok(None);
    }
    let domain = surface.natural_uv_domain_with_nurb(k)?;
    let native_domain = native.natural_uv_domain();
    if domain.min() != native_domain.min() || domain.max() != native_domain.max() {
        return Ok(None);
    }
    let (lo, hi) = (domain.min(), domain.max());
    let span_lo = lo.x.min(lo.y) - (hi.x - lo.x);
    let span_hi = hi.x.max(hi.y) + (hi.y - lo.y);
    if !(span_lo.is_finite() && span_hi.is_finite()) {
        return Ok(None);
    }
    let fixed = if direction == SurfParamType::U {
        [lo.x, hi.x]
    } else {
        [lo.y, hi.y]
    };
    let lines = fixed.map(|value| {
        let (a, b) = if direction == SurfParamType::U {
            (
                Point3::new(value, span_lo, 0.0),
                Point3::new(value, span_hi, 0.0),
            )
        } else {
            (
                Point3::new(span_lo, value, 0.0),
                Point3::new(span_hi, value, 0.0),
            )
        };
        Curve::from(crate::curve::line::Line::from_points(a, b, 3))
    });
    let Some(span) = covered_seam_span(&lines, direction) else {
        return Ok(None);
    };
    Ok(Some(SeamBoundary {
        lines,
        fixed,
        direction,
        span,
    }))
}

/// Raw coincident touches survive touch-list processing. Apply the same edge
/// certificate here before requesting relocation of a missing periodic seam.
fn touches_seam_boundary<O: LoopObject, M: FaceBrep>(
    objects: &M,
    class: &CurveClassification<O>,
    touches: &[crate::intersect::curve_class::p1::TouchData<O>],
    excludes: &mut impl FnMut(Option<O>) -> Result<bool>,
) -> Result<bool> {
    for touch in touches {
        let Some(o) = touch.connected_to else {
            continue;
        };
        let l = o
            .as_loop()
            .ok_or_else(|| null("HasSeamProblem: touch not connected to a loop"))?;
        let lu = objects
            .brep()
            .loop_(l)?
            .loopuse
            .ok_or_else(|| null("HasSeamProblem: loop without loop use"))?;
        if loopuse::is_vertex_loopuse(objects.brep(), lu)? {
            continue;
        }
        let point = usize::try_from(touch.pt_classify_index)
            .ok()
            .and_then(|index| {
                if index == 0 {
                    class.intervals().first().map(|i| &i.start)
                } else {
                    class.intervals().get(index - 1).map(|i| &i.end)
                }
            });
        let excluded = match point.and_then(PointClassification::edge_object) {
            Some(edge) => excludes(Some(edge))?,
            None => false,
        };
        if !excluded {
            return Ok(true);
        }
    }
    Ok(false)
}

/// `HasSeamProblem`: whether the seams of the face's periodic surface are badly
/// represented: crossed by face edges without a vertex there, or not represented by
/// seam edges (allowing for edge/face gaps beyond tolerance). Each periodic direction's
/// seam curve is classified against the face (`class_u`, `class_v`). A whole closed
/// surface with only vertex loops has the unclassified parts of its seams in the face
/// (missing). On a doubly periodic surface a seam that does not meet any loop is missing
/// when the other seam starts in or enters the face (the torus case; crossed only when
/// that other seam touches an edge loop), and both are missing when neither meets a loop
/// and every closed edge loop runs clockwise in 3D. Without stage 2 face properties
/// (`opts.face_props` below `PropStage::Stage2A`), `SetProps_Stage2` runs instead
/// (which calls back here) and its results are returned with `has_problem` `true` (the
/// `SM_SUCCESS`, `1000`, upstream returns as `SmBoolean`).
///
/// `objects` names the face's topology and geometry in the classifications, as for
/// [`crate::query::face::p2::curve_on_classify`]; the seam curves are its temporaries 0 and 1
/// ([`ClassObject::temporary`]).
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id; [`SolidError::InvalidInput`] for
/// handles that cannot name temporaries, a periodic surface without seam curve and for
/// stage 2 properties without seam classifications (upstream dereferences them); those
/// of the periodicity tests, [`FaceProps::set_props_stage2`], the classification
/// predicates; [`SolidError::Unported`] (module docs).
#[allow(clippy::too_many_lines)]
pub fn has_seam_problem<O: LoopObject, M: CurveOnClassifyObjects<O>>(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    objects: &M,
    opts: HasSeamProblemOptions<'_, O>,
) -> Result<SeamCheck<O>> {
    has_seam_problem_cached(k, b, f, objects, opts, &mut CurveOnClassifyCache::default())
}

/// Seam checking on the private copy of `b` that `cache` holds (the temporary
/// classification-copy deviation of `query::face::p2`). Sharing it across U and V
/// preserves lazy gap writes and sibling invalidations in native query order.
fn has_seam_problem_cached<O: LoopObject, M: CurveOnClassifyObjects<O>>(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    objects: &M,
    opts: HasSeamProblemOptions<'_, O>,
    cache: &mut CurveOnClassifyCache,
) -> Result<SeamCheck<O>> {
    has_seam_problem_mut(
        k,
        f,
        &mut SnapshotObjects::new(objects, b, cache.snapshot(k, b)),
        opts,
    )
}

/// [`has_seam_problem`] on the face's own B-rep (`objects`' [`FaceBrep::brep`]): what
/// the seam classifications and the `SetProps_Stage2` they may run leave on the B-rep
/// (UV trim curves, the trimmed cache's tolerance growth, gap caches) stays there, made
/// in upstream's order, and the V seam reads the B-rep as the U seam left it.
///
/// # Errors
///
/// As [`has_seam_problem`].
#[allow(clippy::too_many_lines)]
pub fn has_seam_problem_mut<O: LoopObject, M: CurveOnClassifyBrep<O>>(
    k: &Kernel,
    f: FaceId,
    objects: &mut M,
    opts: HasSeamProblemOptions<'_, O>,
) -> Result<SeamCheck<O>> {
    let HasSeamProblemOptions {
        outer_loop_only,
        periodic_u: opt_periodic_u,
        periodic_v: opt_periodic_v,
        face_props,
    } = opts;

    // Init outputs
    let mut out = SeamCheck {
        has_problem: false,
        class_u: CurveClassification::new(k),
        class_v: CurveClassification::new(k),
        problem: SeamProblem {
            crossed: SurfParamType::Unknown,
            missing: SurfParamType::Unknown,
            near_miss: SurfParamType::Unknown,
        },
        seam_u: None,
        seam_v: None,
    };

    // Use the face's actual surface, as upstream does. A geometry copy drops its
    // owner and would make surface_zone_tol_3d use the system tolerance instead.
    // no work - no surface - return Okay
    let Some(surface) = objects.classify_surface(f)? else {
        return Ok(out);
    };

    // classify periodic surface and prepare for upcoming classifications
    let uv_domain = surface.natural_uv_domain_with_nurb(k)?;
    let closed_c1 = |closed: Tri, val: ContinuityType| {
        closed != Tri::False && val as i32 >= ContinuityType::C1 as i32
    };
    let periodic_u = match (opt_periodic_u, face_props.as_deref()) {
        (Some(p), _) => p,
        (None, Some(fp)) => closed_c1(fp.closed_u, fp.closed_val_u),
        (None, None) => surface.is_periodic(k, &uv_domain, SurfParamType::U)?,
    };
    let periodic_v = match (opt_periodic_v, face_props.as_deref()) {
        (Some(p), _) => p,
        (None, Some(fp)) => closed_c1(fp.closed_v, fp.closed_val_v),
        (None, None) => surface.is_periodic(k, &uv_domain, SurfParamType::V)?,
    };

    // low work - Face->Surface is not periodic - return Okay
    if !periodic_u && !periodic_v {
        out.problem = SeamProblem {
            crossed: SurfParamType::Neither,
            missing: SurfParamType::Neither,
            near_miss: SurfParamType::Neither,
        };
        return Ok(out);
    }

    // locals
    let surface_zone_tol_3d = surface_zone_tol_3d(k, objects.brep(), f, surface)?;
    let mut crossed_u = false;
    let mut crossed_v = false;
    let mut boundary_touches_u = false;
    let mut boundary_touches_v = false;
    let mut missing_u = false;
    let mut missing_v = false;
    let mut near_miss_u = false;
    let mut near_miss_v = false;
    let loops = super::p2::loops(objects.brep(), f, false, None)?;

    // make sure there is a FaceProps that's at least running SmFaceProps::SetProps_Stage2
    let mut local_props;
    let props: &mut FaceProps<O> = if let Some(p) = face_props {
        p
    } else {
        local_props = FaceProps::new();
        // made for this call and dropped after it: nothing reads its touch lists past
        // this call's own doubly periodic cases (`touches_read` below)
        local_props.touch_lists_read = false;
        &mut local_props
    };
    if props.prop_stage < PropStage::Stage2A {
        // run FaceProps->SetProps_Stage2: This is a recursive call after which
        // HasSeamProblem has already run
        let index = if props.face_index == crate::heal::face_props::UNDEF_ULONG {
            0
        } else {
            props.face_index
        };
        props.set_props_stage2_with(
            k,
            objects,
            f,
            index,
            HealerOpType::All,
            &mut |k, objects, f, cu, cv, p| {
                // HasSeamProblem(*m_pCrvClassU, *m_pCrvClassV, .., FALSE, &m_bClosedU,
                // &m_bClosedV, this): an UNSURE closed flag reads as TRUE
                let (closed_u, closed_v) = (p.closed_u != Tri::False, p.closed_v != Tri::False);
                let check = has_seam_problem_mut(
                    k,
                    f,
                    objects,
                    HasSeamProblemOptions {
                        outer_loop_only: false,
                        periodic_u: Some(closed_u),
                        periodic_v: Some(closed_v),
                        face_props: Some(p),
                    },
                )?;
                *cu = check.class_u;
                *cv = check.class_v;
                Ok(crate::heal::face_props::SeamProblem {
                    crossed: check.problem.crossed,
                    missing: check.problem.missing,
                    near_miss: check.problem.near_miss,
                })
            },
        )?;

        // set output and return
        out.class_u = props
            .crv_class_u
            .clone()
            .ok_or_else(|| null("HasSeamProblem: face properties without U seam classification"))?;
        out.class_v = props
            .crv_class_v
            .clone()
            .ok_or_else(|| null("HasSeamProblem: face properties without V seam classification"))?;
        out.problem = SeamProblem {
            crossed: props.bad_crossed_seam_dir,
            missing: props.bad_missing_seam_dir,
            near_miss: props.bad_near_miss_seam_dir,
        };

        // all done: upstream returns SM_SUCCESS (1000) as the SmBoolean result
        out.has_problem = true;
        return Ok(out);
    }

    // arrive here when HasSeamProblems() is called from SetProps_Stage2

    // Not upstream: the seams' touch lists are read by the doubly periodic cases below and
    // by the properties' later stages (`LoopProps::set_props`, stage 3's loop
    // classification). Properties made for this call alone reach neither, unless the
    // surface is doubly periodic by the flags used below.
    // (a shortcut that never changes a result: with `Kernel::memoize_curve_caches` off the
    // lists are collected anyway, to check that)
    let touches_read =
        !k.memoize_curve_caches || props.touch_lists_read || (periodic_u && periodic_v);

    // periodic in U
    if periodic_u {
        let (class, crossed, missing, near_miss, curves, boundary_touches) = classify_seam(
            k,
            f,
            objects,
            SurfParamType::U,
            periodic_u,
            surface_zone_tol_3d,
            outer_loop_only,
            &loops,
            props,
            touches_read,
        )?;
        out.class_u = class;
        out.seam_u = Some(curves);
        boundary_touches_u = boundary_touches;
        (crossed_u, missing_u, near_miss_u) = (crossed, missing, near_miss);
    }

    // periodic in V
    if periodic_v {
        let (class, crossed, missing, near_miss, curves, boundary_touches) = classify_seam(
            k,
            f,
            objects,
            SurfParamType::V,
            periodic_v,
            surface_zone_tol_3d,
            outer_loop_only,
            &loops,
            props,
            touches_read,
        )?;
        out.class_v = class;
        out.seam_v = Some(curves);
        boundary_touches_v = boundary_touches;
        (crossed_v, missing_v, near_miss_v) = (crossed, missing, near_miss);
    }

    // With only isolated vertex loops, the whole closed surface is retained. Fill the
    // unknown portions of each seam, keeping existing vertex hits so insertion connects
    // to the original graph, including shared vertices.
    if super::p3::is_closed_surface_with_vertex_loops(k, objects.brep(), f, Some(&*props))? {
        let this = objects.face(f);
        let seams = [
            (&mut out.class_u, periodic_u),
            (&mut out.class_v, periodic_v),
        ];
        for (class, periodic) in seams {
            if !periodic {
                continue;
            }
            for interval in 0..class.size() {
                let ivl = class.at_mut(interval)?;
                for point in [&mut ivl.start, &mut ivl.mid, &mut ivl.end] {
                    if point.point_class() == PointClassType::Unknown {
                        point.set_class_object(PointClassType::Face, Some(this));
                    }
                }
            }
        }
        missing_u = periodic_u && out.class_u.is_crossing_face(Some(this));
        missing_v = periodic_v && out.class_v.is_crossing_face(Some(this));
    }

    // remember when SeamCrvU / SeamCrvV has no FaceLoop Bndry XSects
    let no_xsect_seam_u = no_xsect(&out.class_u)?;
    let no_xsect_seam_v = no_xsect(&out.class_v)?;

    // If Surface is doubly periodic, handle special torus case: an entire
    // NonIntersecting Seam may be Missing
    if periodic_u && periodic_v {
        let this = objects.face(f);

        // Both seam curves start at (Umin,Vmin). If a nonintersecting seam has this point
        // inside the face, its entire curve is inside. Coincident IN/ON/IN touches can
        // disappear from the processed crossing list.
        let starts_in_face = |class: &CurveClassification<O>| -> Result<bool> {
            Ok(class.size() > 0 && {
                let start = &class.at(0)?.start;
                start.point_class() == PointClassType::Face && start.object() == Some(this)
            })
        };
        let v_start_in_face = starts_in_face(&out.class_v)?;
        let u_start_in_face = starts_in_face(&out.class_u)?;

        // Raw coincident touches remain visible, but their edge witnesses have
        // already received the same geometric verdict as the crossing candidates.
        // use the shared seam point or crossing list to detect a missing SeamU
        if no_xsect_seam_u
            && (v_start_in_face
                || props
                    .done_touch_list_v
                    .first()
                    .is_some_and(|t| t.loop_dir == CrvDirOnFaceType::In))
        {
            missing_u = true;
            mark_in_face(&mut out.class_u, this)?;

            // A boundary crossing can require relocating either seam. Isolated vertex
            // loops only require insertion through their existing vertices.
            if boundary_touches_v {
                crossed_u = true;
                crossed_v = true;
            }
        }

        // use the shared seam point or crossing list to detect a missing SeamV
        if no_xsect_seam_v
            && (u_start_in_face
                || props
                    .done_touch_list_u
                    .first()
                    .is_some_and(|t| t.loop_dir == CrvDirOnFaceType::In))
        {
            missing_v = true;
            mark_in_face(&mut out.class_v, this)?;

            // A boundary crossing can require relocating either seam. Isolated vertex
            // loops only require insertion through their existing vertices.
            if boundary_touches_u {
                crossed_u = true;
                crossed_v = true;
            }
        }
    }

    // If neither seam intersects a boundary on a doubly periodic surface, all closed
    // clockwise area loops describe holes in the retained face. Use the defining curves,
    // not stored loop labels or optional UV trims. Stage 3 loop containment is not
    // available while these Stage 2 properties are built.
    if periodic_u && periodic_v && no_xsect_seam_u && no_xsect_seam_v && !loops.is_empty() {
        let mut all_clockwise = true;
        for &l in &loops {
            // Isolated vertices do not enclose a retained patch. They have no measured
            // loop orientation and cannot disprove missing seams.
            let lu = objects
                .brep()
                .loop_(l)?
                .loopuse
                .ok_or_else(|| null("HasSeamProblem: loop without loop use"))?;
            if loopuse::is_vertex_loopuse(objects.brep(), lu)? {
                continue;
            }
            if !loopuse::is_closed_ptrs(objects.brep(), lu)? {
                all_clockwise = false;
                break;
            }
            // (a failing status is not clockwise)
            let orient = match super::p3::compute_loop_orientation_3d(k, objects.brep(), f, l, None)
            {
                Ok(o) => o,
                Err(e) if must_propagate(&e) => return Err(e),
                Err(_) => OrientType::Unknown,
            };
            if orient != OrientType::Opposite {
                all_clockwise = false;
                break;
            }
        }
        if all_clockwise {
            missing_u = true;
            missing_v = true;
            let this = objects.face(f);
            mark_in_face(&mut out.class_u, this)?;
            mark_in_face(&mut out.class_v, this)?;
        }
    }

    // Other nonintersecting cases remain unresolved. In particular, stored loop
    // order/orientation cannot replace geometric evidence for singly periodic surfaces
    // or ambiguous, degenerate, and mixed-orientation loops.

    out.problem = SeamProblem {
        crossed: sp_of(crossed_u, crossed_v),
        missing: sp_of(missing_u, missing_v),
        near_miss: sp_of(near_miss_u, near_miss_v),
    };
    out.has_problem = crossed_u || crossed_v || missing_u || missing_v;
    Ok(out)
}

// ---- B-rep classification handles ------------------------------------------------------

/// Operation name of [`BrepSeamObjects`].
const OP_SEAM_OBJECTS: &str = "topology::face::p4::BrepSeamObjects";

/// The classification objects of face `f`'s own B-rep for a [`has_seam_problem`] caller
/// that holds [`LoopObject`] handles only (`SmFaceProps::SetProps_Stage2`, the seam
/// checks of `SmFace::MoveSeam` / `SmFace::SplitAtSeam`): upstream's `SmObject` pointers
/// name the B-rep's own entities and geometry. The face, its surface, the B-rep
/// topology, edge curves and UV trim curves are the handles [`LoopObject::from_face`],
/// [`LoopObject::from_face_surface`], [`LoopObject::from_topology`],
/// [`LoopObject::from_edge_curve`] and [`LoopObject::from_trim_curve`] name (and their
/// inverses resolve); the seam curves are the handle type's temporaries
/// ([`ClassObject::temporary`]). Tolerances, points and vertex/face gaps are those
/// stored in `b` (a gap is computed on a snapshot, as `GetVertexFaceGap` fills a lazy
/// cache).
///
/// Over `&mut Brep` the objects are also the [`MergeIntervalBrep`] of
/// `SmFace::SplitAtSeam`'s `MergeIntervals` ([`BrepSeamObjects::for_merge`]): the
/// merge edits the face's own B-rep, with its notifications kept in the objects' own
/// (otherwise empty) records and attribute store.
#[derive(Debug)]
pub struct BrepSeamObjects<'b, O, B = &'b Brep> {
    /// The kernel of the vertex/face gap computation; `None` for the merge objects,
    /// whose merge holds the kernel mutably (a gap is then the vertex use's cached one).
    k: Option<&'b Kernel>,
    b: B,
    f: FaceId,
    face: O,
    surface: Option<O>,
    /// The notification records of the merge's edits (see [`MergeIntervalBrep`]).
    records: crate::topology::topology::NotifyRecords,
    /// The attribute store of the merge's edits.
    attributes: AttributeStore,
    /// The caller's notification environment of the merge's edits (its records,
    /// attributes, context callbacks and identities), when the caller tracks them
    /// ([`BrepSeamObjects::for_merge_notified`]); `None` keeps them in
    /// [`Self::records`] / [`Self::attributes`] without context callbacks.
    notify: Option<edge::NotifyEnv<'b>>,
}

impl<'b, O: LoopObject, B: FaceBrep> BrepSeamObjects<'b, O, B> {
    /// The objects of face `f` of `b`.
    ///
    /// # Errors
    ///
    /// [`SolidError::NotFound`] for a dangling face; [`SolidError::InvalidInput`] when
    /// `O` cannot name the face, its surface, the B-rep topology, edge curves, trim
    /// curves or the seam temporaries (a limitation of the handle type, not an upstream
    /// status).
    pub fn new(k: &'b Kernel, b: B, f: FaceId) -> Result<Self> {
        Self::build(Some(k), b, f)
    }

    /// [`Self::new`] with an optional gap kernel.
    fn build(k: Option<&'b Kernel>, b: B, f: FaceId) -> Result<Self> {
        let no = || {
            SolidError::invalid_input(
                OP_SEAM_OBJECTS,
                "classification handles cannot name the face's topology, curves or seam curves",
            )
        };
        // a handle type names every entity of a kind or none (LoopObject), so the first
        // ids answer for all
        let e0 = EdgeId::from_index(0);
        let eu0 = EdgeuseId::from_index(0);
        let names_all = O::from_topology(EntityRef::Vertex(VertexId::from_index(0))).is_some()
            && O::from_topology(EntityRef::Edge(e0)).is_some()
            && O::from_topology(EntityRef::Vertexuse(VertexuseId::from_index(0))).is_some()
            && O::from_topology(EntityRef::Edgeuse(eu0)).is_some()
            && O::from_edge_curve(e0).is_some()
            && O::from_trim_curve(eu0).is_some()
            && [
                SEAM_U_TEMPS.0,
                SEAM_U_TEMPS.1,
                SEAM_V_TEMPS.0,
                SEAM_V_TEMPS.1,
            ]
            .iter()
            .all(|&i| O::temporary(i, ClassObjectKind::Curve).is_some());
        if !names_all {
            return Err(no());
        }
        let surface = if b.brep().face(f)?.surface.is_some() {
            Some(O::from_face_surface(f).ok_or_else(no)?)
        } else {
            None
        };
        Ok(Self {
            k,
            b,
            f,
            face: O::from_face(f).ok_or_else(no)?,
            surface,
            records: crate::topology::topology::NotifyRecords::new(),
            attributes: AttributeStore::default(),
            notify: None,
        })
    }

    /// The B-rep entity `o` names (the face handle included).
    pub(crate) fn entity(&self, o: O) -> Option<EntityRef> {
        if o == self.face {
            return Some(EntityRef::Face(self.f));
        }
        o.as_topology()
    }

    /// The handle of B-rep entity `t` ([`Self::new`] checked that `O` names topology, so
    /// the face handle fallback is never taken).
    fn topology(&self, t: EntityRef) -> O {
        match t {
            EntityRef::Face(f) if f == self.f => self.face,
            _ => O::from_topology(t).unwrap_or(self.face),
        }
    }
}

impl<O: LoopObject, B: FaceBrep> ClassGeometry<O> for BrepSeamObjects<'_, O, B> {
    fn curve(&self, o: O) -> Option<&Curve> {
        if let Some(e) = o.as_edge_curve() {
            return self.b.brep().edge(e).ok()?.curve.as_ref();
        }
        if let Some(eu) = o.as_trim_curve() {
            return eu1::uv_trim_curve(self.b.brep(), eu).ok()?.0;
        }
        None
    }

    fn surface(&self, o: O) -> Option<&Surface> {
        if self.surface == Some(o) {
            return self.b.brep().face(self.f).ok()?.surface.as_ref();
        }
        None
    }

    fn volume(&self, _o: O) -> Option<&Volume> {
        None
    }

    fn point(&self, o: O) -> Option<Point3> {
        self.classification_vertex_point(o)
    }

    fn classification_vertex_point(&self, vertex: O) -> Option<Point3> {
        match self.entity(vertex)? {
            EntityRef::Vertex(v) => self.b.brep().vertex(v).ok().map(|v| v.point),
            _ => None,
        }
    }

    fn topology_zone_tol_3d(&self, object: O) -> Option<f64> {
        match self.entity(object)? {
            EntityRef::Vertex(v) => self.b.brep().vertex(v).ok().map(|v| v.tolerance),
            EntityRef::Edge(e) => self.b.brep().edge(e).ok().map(|e| e.tolerance),
            EntityRef::Face(f) => self.b.brep().face(f).ok().map(|f| f.tolerance),
            _ => None,
        }
    }

    fn vertex_face_gap(&self, vertex: O, surface: &Surface, face: Option<O>) -> Option<f64> {
        let EntityRef::Vertex(v) = self.entity(vertex)? else {
            return None;
        };
        let f = match face {
            Some(h) => match self.entity(h)? {
                EntityRef::Face(f) => f,
                _ => return None,
            },
            // the face whose surface `surface` is (`SmSurface::GetFace`)
            None => self
                .b
                .brep()
                .faces()
                .iter()
                .find(|(_, r)| r.surface.as_ref().is_some_and(|s| std::ptr::eq(s, surface)))
                .map(|(f, _)| f)?,
        };
        let vu = vertex::vertexuse_of_face(self.b.brep(), v, Some(f)).ok()??;
        let Some(k) = self.k else {
            // the merge objects: the vertex use's gap when there is none or it is
            // cached; an uncached gap is unresolved (the merge holds the kernel)
            if !vertexuse::has_vertex_face_gap(self.b.brep(), vu).ok()? {
                return Some(0.0);
            }
            let gap = self.b.brep().vertexuse(vu).ok()?.vertex_face_gap;
            return gap.is_init().then_some(gap.gap_3d);
        };
        let mut snapshot = self.b.brep().clone_sharing_surface_caches();
        let gap = vertexuse::vertex_face_gap(k, &mut snapshot, vu, false).ok()?;
        Some(gap.map_or(0.0, |g| g.gap_3d))
    }

    fn topology_entity(&self, object: O) -> Option<(&Brep, EntityRef)> {
        Some((self.b.brep(), self.entity(object)?))
    }

    fn topology_handle(&self, entity: EntityRef) -> Option<O> {
        Some(self.topology(entity))
    }
}

impl<O: LoopObject, B: FaceBrep> CurveOnClassifyObjects<O> for BrepSeamObjects<'_, O, B> {
    fn face(&self, f: FaceId) -> O {
        self.topology(EntityRef::Face(f))
    }

    fn vertex(&self, v: VertexId) -> O {
        self.topology(EntityRef::Vertex(v))
    }

    fn edge(&self, e: EdgeId) -> O {
        self.topology(EntityRef::Edge(e))
    }

    fn vertexuse(&self, vu: VertexuseId) -> O {
        self.topology(EntityRef::Vertexuse(vu))
    }

    fn edgeuse(&self, eu: EdgeuseId) -> O {
        self.topology(EntityRef::Edgeuse(eu))
    }

    fn edge_curve(&self, e: EdgeId) -> O {
        O::from_edge_curve(e).unwrap_or(self.face)
    }

    fn trim_curve(&self, eu: EdgeuseId) -> O {
        O::from_trim_curve(eu).unwrap_or(self.face)
    }

    fn face_surface(&self, f: FaceId) -> Option<O> {
        if f == self.f {
            self.surface
        } else {
            None
        }
    }

    fn loop_id(&self, tgt_loop: O) -> Option<LoopId> {
        tgt_loop.as_loop()
    }

    fn direct_brep_boundary(&self) -> bool {
        let v0 = EntityRef::Vertex(VertexId::from_index(0));
        let e0 = EdgeId::from_index(0);
        let v_ok =
            O::from_topology(v0).is_some_and(|h| h != self.face && h.as_topology() == Some(v0));
        let e_ok =
            O::from_edge_curve(e0).is_some_and(|h| h != self.face && h.as_edge_curve() == Some(e0));
        v_ok && e_ok
    }
}

/// `pFace->HasSeamProblem(..)` for a caller holding [`LoopObject`] handles only:
/// [`has_seam_problem`] with the face's own B-rep objects ([`BrepSeamObjects`]).
///
/// # Errors
///
/// Those of [`BrepSeamObjects::new`] and [`has_seam_problem`].
pub fn has_seam_problem_in_brep<O: LoopObject>(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    opts: HasSeamProblemOptions<'_, O>,
) -> Result<SeamCheck<O>> {
    has_seam_problem_in_brep_cached(k, b, f, opts, &mut CurveOnClassifyCache::default())
}

impl<O: LoopObject> ClassGeometryMut<O> for BrepSeamObjects<'_, O, &mut Brep> {
    fn curve_mut(&mut self, o: O) -> Option<&mut Curve> {
        match o.as_edge_curve() {
            Some(e) => self.b.edge_mut(e).ok()?.curve.as_mut(),
            None => None,
        }
    }
    fn topology_entity_mut(&mut self, o: O) -> Option<(&mut Brep, EntityRef)> {
        let e = self.entity(o)?;
        Some((&mut *self.b, e))
    }
}

impl<'b, O: LoopObject> BrepSeamObjects<'b, O, &'b mut Brep> {
    /// The objects of face `f` of `b` for `SmFace::SplitAtSeam`'s `MergeIntervals`
    /// ([`CurveClassification::merge_intervals_mut`]), which holds the kernel
    /// mutably: a vertex/face gap is the vertex use's cached one.
    ///
    /// # Errors
    ///
    /// As [`BrepSeamObjects::new`].
    pub fn for_merge(b: &'b mut Brep, f: FaceId) -> Result<Self> {
        Self::build(None, b, f)
    }

    /// [`Self::for_merge`] notifying the merge's edits through `notify` (upstream's
    /// `SmObject::Notify` reaches the context's system callback, e.g. a healer's
    /// `SmTrackTopologyChanges`), under `notify`'s identities.
    ///
    /// # Errors
    ///
    /// As [`BrepSeamObjects::new`].
    pub fn for_merge_notified(
        b: &'b mut Brep,
        f: FaceId,
        notify: edge::NotifyEnv<'b>,
    ) -> Result<Self> {
        let mut objects = Self::build(None, b, f)?;
        objects.notify = Some(notify);
        Ok(objects)
    }
}

/// The face's own B-rep for every topology handle: `MergeIntervals` edits the
/// entities upstream's `SmObject` pointers name. Its notifications go to the objects'
/// own records under `loopuse::notify_ref` identities (the B-rep carries no
/// attribute store or context callbacks), with a split edge's new curve named the
/// same way.
impl<O: LoopObject> MergeIntervalBrep<O> for BrepSeamObjects<'_, O, &mut Brep> {
    fn growth_is_bounded(&self) -> bool {
        // the seam merge copies the seam the body already carries; on imported data the gap
        // is the data's own error, and growth is upstream's (§8, imported data)
        false
    }
    fn merge_context(&mut self, o: O) -> Option<MergeContext<'_, O>> {
        let target = self.entity(o)?;
        if !matches!(
            target,
            EntityRef::Vertex(_) | EntityRef::Edge(_) | EntityRef::Face(_) | EntityRef::Region(_)
        ) {
            return None;
        }
        let (f, face) = (self.f, self.face);
        Some(MergeContext {
            brep: &mut *self.b,
            target,
            handle: Box::new(move |e| match e {
                EntityRef::Face(x) if x == f => face,
                _ => O::from_topology(e).unwrap_or(face),
            }),
            notifications: match self.notify.as_mut() {
                Some(n) => edge::NotifyEnv {
                    records: &mut *n.records,
                    attributes: &mut *n.attributes,
                    context: n.context.as_deref_mut(),
                    key_of: n.key_of,
                },
                None => edge::NotifyEnv {
                    records: &mut self.records,
                    attributes: &mut self.attributes,
                    context: None,
                    key_of: &loopuse::notify_ref,
                },
            },
            curve_ref: &merge_curve_ref,
        })
    }
}

/// The identity of edge `e`'s curve of type `type_code` made by a seam merge: the
/// edge's [`loopuse::notify_ref`] key in a kind of its own.
fn merge_curve_ref(e: EdgeId, type_code: i64) -> ObjectRef {
    ObjectRef {
        type_code,
        key: ObjectKey(1 + (11_u64 << 32) + u64::from(e.index())),
    }
}

impl<O, B: FaceBrep> FaceBrep for BrepSeamObjects<'_, O, B> {
    fn brep(&self) -> &Brep {
        self.b.brep()
    }
}

impl<O: LoopObject> CurveOnClassifyBrep<O> for BrepSeamObjects<'_, O, &mut Brep> {
    fn brep_mut(&mut self) -> &mut Brep {
        self.b
    }
}

/// [`has_seam_problem_in_brep`] on the face's B-rep in place
/// ([`has_seam_problem_mut`] over [`BrepSeamObjects`]): what the seam check leaves on
/// the B-rep stays there, as upstream's `const` `HasSeamProblem` leaves it.
///
/// # Errors
///
/// Those of [`BrepSeamObjects::new`] and [`has_seam_problem`].
pub fn has_seam_problem_in_brep_mut<O: LoopObject>(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    opts: HasSeamProblemOptions<'_, O>,
) -> Result<SeamCheck<O>> {
    let mut objects = BrepSeamObjects::new(k, b, f)?;
    has_seam_problem_mut(k, f, &mut objects, opts)
}

/// The B-rep seam objects with caller-owned query state, for the mutable healer.
pub(crate) fn has_seam_problem_in_brep_cached<O: LoopObject>(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    opts: HasSeamProblemOptions<'_, O>,
    cache: &mut CurveOnClassifyCache,
) -> Result<SeamCheck<O>> {
    let objects = BrepSeamObjects::new(k, b, f)?;
    has_seam_problem_cached(k, b, f, &objects, opts, cache)
}

/// The seam problem of face `f` as the face's own check reads it (its tests 29, 31 and 36):
/// with the default options, and none where the classification fails.
///
/// # Errors
///
/// An unported call, a cancellation or a required preparation.
pub fn face_seam_problem(k: &Kernel, b: &mut Brep, f: FaceId) -> Result<SeamProblem> {
    let check = crate::error::ignored(has_seam_problem_in_brep_mut::<HealLoopHandle>(
        k,
        b,
        f,
        HasSeamProblemOptions::default(),
    ))?;
    Ok(check.map_or(
        SeamProblem {
            crossed: SurfParamType::Neither,
            missing: SurfParamType::Neither,
            near_miss: SurfParamType::Neither,
        },
        |c| c.problem,
    ))
}

// ---- AssertValid helpers (sm_GetLoopSampleUVPoint, sm_AssertTestFace37) -------------------

/// `sm_GetLoopSampleUVPoint(pLoop, rUVPoint)` (file static of `SmFace.cpp`): the UV
/// point at the middle (`NormalizedEvaluate(0.5, TRUE, ..)`) of the first edge use of
/// the loop that evaluates; `None` for a vertex loop and a loop whose edge uses all
/// fail (a missing UV trim curve is made, as upstream).
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id; those of the loop's edge-use walk;
/// [`SolidError::Unported`] from the evaluation (its other failures move on to the next
/// edge use, as upstream).
fn loop_sample_uv_point(k: &Kernel, b: &mut Brep, l: LoopId) -> Result<Option<Point2>> {
    let edgeuses = match b.loop_(l)?.loopuse {
        Some(lu) => eu1::loopuse_edgeuses(b, lu)?,
        None => Vec::new(),
    };
    for eu in edgeuses {
        match eu3::normalized_evaluate(k, b, eu, 0.5, true, false, true) {
            Ok(e) => return Ok(Some(Point2::new(e.point.x, e.point.y))),
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => (),
        }
    }

    // arrive here for VertexLoops and Loops with no usable UVTrimCurve
    Ok(None)
}

/// `sm_AssertTestFace37(pFace)` (`SmFace::AssertValid` test 37): whether every inner
/// loop of the face lies inside its outer loop (the first loop) and outside every other
/// inner loop, judged at one sample UV point per inner loop (`loop_sample_uv_point`)
/// with `SmLoop::ContainsUVPoint` to the face tolerance mapped to UV. An inner loop
/// outside or on the boundary of the outer loop, or inside another inner loop, fails;
/// a face with fewer than two loops, an inner loop without a sample point and an
/// unknown containment pass.
///
/// Not upstream (with `Kernel::memoize_curve_caches`): an inner loop whose
/// winding hull (`query::loop::WindingHull`) excludes the sample point is not
/// walked for it, since its walk cannot answer inside there and cannot fail or edit the
/// B-rep; the result is the same, and a face with many inner loops no longer walks
/// every one of them from every other's sample point.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id; [`SolidError::InvalidInput`] for a face
/// without surface that has a sampled inner loop (upstream dereferences null); those
/// of [`crate::query::loop::contains_uv_point`] and `MapTo2d`.
pub fn assert_test_face37(k: &Kernel, b: &mut Brep, f: FaceId) -> Result<bool> {
    use crate::geom::point_set::PointContainment;
    use crate::query::r#loop::{contains_uv_point, lacks_uv_trim, WindingHull};
    const INNER_LOOP_INDEX_THRESHOLD: usize = 8;

    // locals
    let loops = super::p2::loops(b, f, false, None)?;
    let num_loops = loops.len();

    // no work - a Face with fewer than 2 Loops has no nesting to check
    if num_loops < 2 {
        return Ok(true);
    }

    // the OuterLoop is the first Loop in the Faceuse Loopuse list
    let Some(&outer_loop) = loops.first() else {
        return Ok(true);
    };

    let zone_tol_3d = super::p2::tolerance(b, f)?;

    // (not upstream) the loops' winding hulls, none without the memos, and which loops
    // lack a UV trim: only such a loop may have a trim made (and its edge edited) when
    // it is sampled or walked, so the hulls are taken again after that before they are
    // read. With more than 8 inner loops, a 2D UV SpatialIndex over conservatively padded
    // inner-loop hulls prunes inner-loop pairs from O(L²) to O(L log L) while visiting
    // every non-excluded candidate in exact ascending loop order.
    let use_hulls = k.memoize_curve_caches;
    let hulls_of = |b: &Brep| -> Vec<(Option<WindingHull>, bool)> {
        loops
            .iter()
            .map(|&l| (WindingHull::of(k, b, l), lacks_uv_trim(b, l)))
            .collect()
    };
    let mut hulls: Vec<(Option<WindingHull>, bool)> =
        if use_hulls { hulls_of(&*b) } else { Vec::new() };
    let mut hull_index: Option<crate::topology::brep::validation::spatial::SpatialIndex> = None;
    let mut cached_nat_domain: Option<Option<Extent2d>> = None;
    let mut stale = false;
    let may_build = |hulls: &[(Option<WindingHull>, bool)], i: usize| {
        hulls.get(i).is_none_or(|&(_, lacking)| lacking)
    };

    // for every InnerLoop
    for (ii, &inner_loop) in loops.iter().enumerate().skip(1) {
        let sampled = loop_sample_uv_point(k, b, inner_loop)?;
        stale |= use_hulls && may_build(&hulls, ii);
        let Some(sample_uv) = sampled else {
            continue; // inconclusive - nothing to classify
        };

        let uv_tol = {
            let surface = b.face(f)?.surface.as_ref().ok_or_else(|| {
                SolidError::invalid_input(OP, "AssertTestFace37: face without surface")
            })?;
            crate::surface::surface::p1::map_to_2d(k, zone_tol_3d, sample_uv, surface)?
        };

        // every InnerLoop must lie inside the OuterLoop
        let containment = contains_uv_point(k, b, outer_loop, None, sample_uv, uv_tol)?.containment;
        stale |= use_hulls && may_build(&hulls, 0);
        if containment == PointContainment::Outside || containment == PointContainment::OnBoundary {
            return Ok(false);
        }

        if stale {
            hulls = hulls_of(&*b);
            hull_index = None;
            cached_nat_domain = None;
            stale = false;
        }

        // (not upstream) whether the sample is on a side of the surface's natural
        // domain, as the walk first tests it: only a sample off the sides is excluded
        let on_domain_side = if use_hulls {
            let nat_domain = *cached_nat_domain.get_or_insert_with(|| {
                let face = b.face(f).ok()?;
                let surface = face.surface.as_ref()?.clone_for_evaluation().ok()?;
                surface.natural_uv_domain_with_nurb(k).ok()
            });
            on_natural_domain_side_cached(k, b, f, sample_uv, zone_tol_3d, uv_tol, nat_domain)
                .unwrap_or(true)
        } else {
            true
        };

        // no InnerLoop may lie inside another InnerLoop
        let mut fallback_start: Option<usize> = Some(1);
        if use_hulls
            && !on_domain_side
            && num_loops > INNER_LOOP_INDEX_THRESHOLD + 1
            && sample_uv.x.is_finite()
            && sample_uv.y.is_finite()
        {
            let q_pad = 2e-6 * (1.0 + sample_uv.x.abs().max(sample_uv.y.abs()));
            if q_pad.is_finite() {
                let index = hull_index.get_or_insert_with(|| build_winding_hull_index(&hulls));
                let query = crate::geom::extent3d::Extent3d::from_point(Point3::new(
                    sample_uv.x,
                    sample_uv.y,
                    0.0,
                ));
                let candidates = index.boxes_in_box(&query, q_pad);
                fallback_start = None;
                for slot in candidates {
                    let jj = slot + 1;
                    if jj == ii {
                        continue;
                    }
                    let Some(&other) = loops.get(jj) else {
                        continue;
                    };
                    let excluded = hulls
                        .get(jj)
                        .and_then(|&(h, _)| h)
                        .is_some_and(|h| h.excludes(sample_uv, on_domain_side));
                    if excluded {
                        continue;
                    }
                    let inside = contains_uv_point(k, b, other, None, sample_uv, uv_tol)?
                        .containment
                        == PointContainment::Inside;
                    stale |= may_build(&hulls, jj);
                    if inside {
                        return Ok(false);
                    }
                    if stale {
                        // A walk lazily built a trim and may have altered hulls; finish the
                        // remaining inner loops via the direct scan after refreshing hulls.
                        fallback_start = Some(jj + 1);
                        break;
                    }
                }
            }
        }

        if let Some(start) = fallback_start {
            for (jj, &other) in loops.iter().enumerate().skip(start) {
                if jj == ii {
                    continue;
                }
                if stale {
                    hulls = hulls_of(&*b);
                    hull_index = None;
                    cached_nat_domain = None;
                    stale = false;
                }
                let excluded = hulls
                    .get(jj)
                    .and_then(|&(h, _)| h)
                    .is_some_and(|h| h.excludes(sample_uv, on_domain_side));
                if excluded {
                    continue;
                }
                let inside = contains_uv_point(k, b, other, None, sample_uv, uv_tol)?.containment
                    == PointContainment::Inside;
                stale |= use_hulls && may_build(&hulls, jj);
                if inside {
                    return Ok(false);
                }
            }
        }
    }

    // arrive here when all InnerLoops are properly nested
    Ok(true)
}

/// Conservatively padded 2D UV box for `WindingHull` matching `WindingHull::excludes`'s
/// `1e-6 * (1 + span + max(|lo|, |hi|) + |x|)` tolerance (factor 2× on both stored box and
/// query margin so IEEE-754 rounding never drops a non-excluded hull). Non-finite hulls
/// return `None` so `SpatialIndex` treats them as unbounded.
fn winding_hull_box(
    h: crate::query::r#loop::WindingHull,
) -> Option<crate::geom::extent3d::Extent3d> {
    let (lo, hi) = h.bounds();
    if !(lo.x.is_finite() && lo.y.is_finite() && hi.x.is_finite() && hi.y.is_finite()) {
        return None;
    }
    let pad_u = 2e-6 * (1.0 + (hi.x - lo.x) + lo.x.abs().max(hi.x.abs()));
    let pad_v = 2e-6 * (1.0 + (hi.y - lo.y) + lo.y.abs().max(hi.y.abs()));
    let (min_x, max_x) = (lo.x - pad_u, hi.x + pad_u);
    let (min_y, max_y) = (lo.y - pad_v, hi.y + pad_v);
    (min_x.is_finite()
        && max_x.is_finite()
        && min_y.is_finite()
        && max_y.is_finite()
        && min_x <= max_x
        && min_y <= max_y)
        .then(|| crate::geom::extent3d::Extent3d::from_bounds(min_x, min_y, 0.0, max_x, max_y, 0.0))
}

/// Builds a 2D UV `SpatialIndex` over inner loops `hulls[1..]`.
fn build_winding_hull_index(
    hulls: &[(Option<crate::query::r#loop::WindingHull>, bool)],
) -> crate::topology::brep::validation::spatial::SpatialIndex {
    crate::topology::brep::validation::spatial::SpatialIndex::new(
        hulls
            .iter()
            .skip(1)
            .map(|&(h, _)| h.and_then(winding_hull_box)),
    )
}

/// Not upstream: whether `uv` lies on a side of the natural domain of face `f`'s
/// surface at the UV tolerance `SmLoop::ContainsUVPoint` maps the face's tolerance to
/// there (its first test, reusing the cached natural domain and already-mapped `uv_tol`
/// when `face.tolerance` matches `zone_tol_3d`); `None` where a step fails (the walk then
/// returns that failure itself).
fn on_natural_domain_side_cached(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    uv: Point2,
    zone_tol_3d: f64,
    uv_tol: f64,
    natural_domain: Option<Extent2d>,
) -> Option<bool> {
    let domain = natural_domain?;
    let face = b.face(f).ok()?;
    let tol_uv = if face.tolerance.to_bits() == zone_tol_3d.to_bits() {
        uv_tol
    } else {
        let surface = face.surface.as_ref()?.clone_for_evaluation().ok()?;
        crate::surface::surface::p1::map_to_2d(k, face.tolerance, uv, &surface).ok()?
    };
    Some(domain.point_boundaries(uv, tol_uv) != 0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::det;
    use crate::math::{Point3, Vec3};
    use crate::nurbs::b_spline_curve::BSplineCurve;
    use crate::nurbs::nurbs_crv::allocate_nurb_curve;
    use crate::surface::plane::Plane;
    use crate::topology::{Faceuse, Loopuse, LoopuseStart, Vertexuse, VertexuseOwner};

    #[test]
    fn find_vertex_sector_lifts_uv_curve_on_plane_surface() {
        let mut b = Brep::new();
        let shell = b.add_shell().unwrap();
        let face = b.add_face(shell).unwrap();
        b.face_mut(face).unwrap().surface =
            Some(Surface::from(Plane::from_normal(Point3::ZERO, Vec3::Z)));

        let faceuse = b
            .add_faceuse_record(Faceuse {
                face: Some(face),
                ..Faceuse::default()
            })
            .unwrap();
        b.face_mut(face).unwrap().faceuse = Some(faceuse);
        let loopuse = b
            .add_loopuse_record(Loopuse {
                faceuse: Some(faceuse),
                ..Loopuse::default()
            })
            .unwrap();
        b.faceuse_mut(faceuse).unwrap().loopuses.push(loopuse);
        let vertex = b.add_vertex(Point3::ZERO).unwrap();
        let vertexuse = b
            .add_vertexuse_record(Vertexuse {
                vertex: Some(vertex),
                owner: VertexuseOwner::Loopuse(Some(loopuse)),
                ..Vertexuse::default()
            })
            .unwrap();
        b.loopuse_mut(loopuse).unwrap().start = LoopuseStart::Vertexuse(Some(vertexuse));
        b.vertex_mut(vertex).unwrap().vertexuses.push(vertexuse);

        let mut uv_data = allocate_nurb_curve(2, 2, 5).unwrap();
        for (point, (u, v)) in
            uv_data
                .cpts_mut()
                .iter_mut()
                .zip([(0.1, 0.2), (0.5, 0.9), (0.9, 0.3)])
        {
            point.x = u;
            point.y = v;
            point.z = f64::MAX;
            point.w = -f64::MAX;
        }
        uv_data
            .knots_mut()
            .copy_from_slice(&[0.0, 0.0, 0.0, 1.0, 1.0, 1.0]);
        let uv_curve = Curve::from(BSplineCurve::from_nurb(uv_data, 2, false));
        let result = find_vertex_sector(
            &Kernel::default(),
            &mut b,
            face,
            FindVertexSectorArgs {
                vertex,
                curve: &uv_curve,
                uv_curve: None,
                param_at_vertex: 0.0,
                param_ivl_end: 1.0,
                orientation: OrientType::Same,
                zone_tol_3d: 0.0,
                validate_sector: false,
                uv_space_okay: true,
            },
        )
        .unwrap();

        assert_eq!(result.vertexuse, Some(vertexuse));
    }

    #[test]
    fn find_vertex_sector_handles_second_generatrix_at_cone_apex_without_uv_curve() -> Result<()> {
        let mut k = Kernel::default();
        let mut cone =
            crate::primitive::api_primitives::create_cone(&mut k, Point3::ZERO, 5.0, 0.0, 25.0)?;
        cone.set_editing_enabled(true);
        let cone_face = cone
            .faces()
            .ids()
            .find(|&f| {
                cone.face(f)
                    .ok()
                    .and_then(|fc| fc.surface.as_ref())
                    .is_some_and(|s| {
                        matches!(s.kind(), crate::surface::surface::SurfaceKind::Cone(_))
                    })
            })
            .expect("conical face");
        let apex = cone
            .vertices()
            .ids()
            .find(|&v| {
                cone.vertex(v)
                    .is_ok_and(|vt| (vt.point.z - 25.0).abs() < 1e-6)
            })
            .expect("cone apex vertex");
        let p_apex = cone.vertex(apex)?.point;
        let p_neg = Point3::new(0.0, -3.0, 10.0);
        let p_pos = Point3::new(0.0, 3.0, 10.0);

        let mut state = crate::topology::brep::p2::ArenaNotifyState::new(&cone);
        let v_neg = {
            let mut env = state.env(None);
            crate::topology::brep::p9::make_vertex_loop(
                &mut cone,
                cone_face,
                p_neg,
                OrientType::Same,
                &mut env,
            )?
            .1
        };
        let v_pos = {
            let mut env = state.env(None);
            crate::topology::brep::p9::make_vertex_loop(
                &mut cone,
                cone_face,
                p_pos,
                OrientType::Same,
                &mut env,
            )?
            .1
        };

        let l1 = Curve::from(crate::curve::line::Line::create_line_segment(
            3, p_apex, p_neg, None,
        )?);
        let l2 = Curve::from(crate::curve::line::Line::create_line_segment(
            3, p_apex, p_pos, None,
        )?);
        let mut eo1 = crate::topology::brep::p5::EdgeInFace::default();
        crate::topology::brep::p5::make_edge_in_face(
            &mut k,
            &mut cone,
            true,
            Some(cone_face),
            Some(apex),
            Some(v_neg),
            l1.clone(),
            None,
            l1.natural_interval(),
            OrientType::Same,
            1e-5,
            &mut eo1,
            None,
        )?;
        assert!(eo1.edge.is_some(), "first slit from cone apex must imprint");

        let sector = find_vertex_sector(
            &k,
            &mut cone,
            cone_face,
            FindVertexSectorArgs {
                vertex: apex,
                curve: &l2,
                uv_curve: None,
                param_at_vertex: l2.natural_interval().min(),
                param_ivl_end: l2.natural_interval().max(),
                orientation: OrientType::Same,
                zone_tol_3d: 1e-5,
                validate_sector: false,
                uv_space_okay: true,
            },
        )?;
        assert!(
            sector.vertexuse.is_some(),
            "second generatrix leaving cone apex must find its vertex sector without a UV curve"
        );

        let mut eo2 = crate::topology::brep::p5::EdgeInFace::default();
        crate::topology::brep::p5::make_edge_in_face(
            &mut k,
            &mut cone,
            true,
            Some(cone_face),
            Some(apex),
            Some(v_pos),
            l2.clone(),
            None,
            l2.natural_interval(),
            OrientType::Same,
            1e-5,
            &mut eo2,
            None,
        )?;
        assert!(
            eo2.edge.is_some(),
            "second slit from cone apex must imprint"
        );
        Ok(())
    }

    /// A stored edge may miss the 3D meridian while its boundary on the
    /// cylinder crosses the periodic seam. The normal gap is representation
    /// error, not evidence that the face's boundary stays on one side.
    #[test]
    fn an_offset_boundary_still_crosses_its_cylinders_seam() {
        use crate::curve::line::Line;
        use crate::heal::face_props::HealerOpType;
        use crate::kernel::UpstreamFixes;
        use crate::primitive::api_primitives::create_cylinder_surface;
        use crate::topology::brep::p1::HealLoopHandle;
        use crate::topology::{
            Edge, Edgeuse, EdgeuseId, EdgeuseOwner, FaceuseId, Loop, LoopId, LoopuseId, Region,
            Shell, VertexuseId,
        };

        let k = Kernel {
            fixes: UpstreamFixes::all(),
            ..Kernel::default()
        };
        let mut b = Brep::new();
        let region = b
            .add_region_record(Region {
                in_brep: true,
                ..Region::default()
            })
            .unwrap();
        let shell = b
            .add_shell_record(Shell {
                region: Some(region),
                ..Shell::default()
            })
            .unwrap();
        let face = b.add_face(shell).unwrap();
        let mut surface = Surface::from(
            create_cylinder_surface(&k, Point3::new(0.0, 0.0, -1.0), 1.0, 3.0).unwrap(),
        );
        surface.set_owner(Some(ObjectRef {
            type_code: crate::topology::face::p2::TYPE,
            key: ObjectKey(1),
        }));
        let domain = surface.natural_uv_domain_with_nurb(&k).unwrap();
        let tolerance = b.tolerance();
        {
            let f = b.face_mut(face).unwrap();
            f.surface = Some(surface);
            f.uv_domain = domain;
            f.tolerance = tolerance;
            f.faceuse = Some(FaceuseId::from_index(0));
            f.loops.push(LoopId::from_index(0));
        }
        for (i, orientation) in [OrientType::Same, OrientType::Opposite]
            .into_iter()
            .enumerate()
        {
            b.add_faceuse_record(Faceuse {
                shell: Some(shell),
                face: Some(face),
                mate: Some(FaceuseId::from_index((1 - i) as u32)),
                orientation,
                loopuses: vec![LoopuseId::from_index(i as u32)],
                ..Faceuse::default()
            })
            .unwrap();
            b.add_loopuse_record(Loopuse {
                faceuse: Some(FaceuseId::from_index(i as u32)),
                loop_: Some(LoopId::from_index(0)),
                mate: Some(LoopuseId::from_index((1 - i) as u32)),
                start: LoopuseStart::Edgeuse(Some(EdgeuseId::from_index((4 * i) as u32))),
                orientation: OrientType::Same,
            })
            .unwrap();
        }
        b.add_loop_record(Loop {
            face,
            edges: Vec::new(),
            loopuse: Some(LoopuseId::from_index(0)),
        })
        .unwrap();

        let x = 1.0 + 1.0 / 1_048_576.0;
        let half_width = 1.0 / 512.0;
        let points = [
            Point3::new(x, -half_width, 0.0),
            Point3::new(x, half_width, 0.0),
            Point3::new(x, half_width, 1.0),
            Point3::new(x, -half_width, 1.0),
        ];
        let vertices = points.map(|p| b.add_vertex(p).unwrap());
        let seam = Curve::from(Line::from_points(
            Point3::new(1.0, 0.0, -1.0),
            Point3::new(1.0, 0.0, 2.0),
            3,
        ));
        for i in 0..4 {
            let curve = Curve::from(Line::from_points(points[i], points[(i + 1) % 4], 3));
            let interval = curve.natural_interval();
            assert!(seam
                .proved_disjoint(&k, seam.natural_interval(), &curve, interval)
                .unwrap());
            b.add_edge_record(Edge {
                vertices: [vertices[i], vertices[(i + 1) % 4]],
                edgeuses: vec![
                    EdgeuseId::from_index(i as u32),
                    EdgeuseId::from_index((4 + i) as u32),
                ],
                interval,
                tolerance,
                curve: Some(curve),
            })
            .unwrap();
        }
        for side in 0..2 {
            for i in 0..4 {
                let at = 4 * side + i;
                let vertex = vertices[(i + side) % 4];
                let vu = b
                    .add_vertexuse_record(Vertexuse {
                        vertex: Some(vertex),
                        owner: VertexuseOwner::Edgeuse(Some(EdgeuseId::from_index(at as u32))),
                        ..Vertexuse::default()
                    })
                    .unwrap();
                assert_eq!(vu, VertexuseId::from_index(at as u32));
                b.vertex_mut(vertex).unwrap().vertexuses.push(vu);
                b.add_edgeuse_record(Edgeuse {
                    edge: Some(EdgeId::from_index(i as u32)),
                    owner: EdgeuseOwner::Loopuse(Some(LoopuseId::from_index(side as u32))),
                    ccw: Some(EdgeuseId::from_index(
                        (4 * side + (i + 1 + 2 * side) % 4) as u32,
                    )),
                    cw: Some(EdgeuseId::from_index(
                        (4 * side + (i + 3 - 2 * side) % 4) as u32,
                    )),
                    vertexuse: Some(vu),
                    orientation: if side == 0 {
                        OrientType::Same
                    } else {
                        OrientType::Opposite
                    },
                    ..Edgeuse::default()
                })
                .unwrap();
            }
        }
        let mut props: FaceProps<HealLoopHandle> = FaceProps::new();
        props
            .set_props_stage2_mut(&k, &mut b, face, 0, HealerOpType::All)
            .unwrap();
        let objects = BrepSeamObjects::<HealLoopHandle, _>::new(&k, &b, face).unwrap();
        assert!(props
            .crv_class_u
            .as_ref()
            .unwrap()
            .is_crossed_by_edge(&objects)
            .unwrap());
        assert!(props.bad_crossed_seam.is_true());
        assert_eq!(props.bad_crossed_seam_dir, SurfParamType::U);
    }
    #[test]
    fn seam_trim_identity_uses_the_whole_curve() {
        use crate::curve::line::Line;
        use crate::nurbs::crv_basic::Curve as NurbCurve;
        use crate::nurbs::math::{CPoint, NOW};

        let along = Curve::from(Line::from_points(
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(0.0, 1.0, 0.0),
            2,
        ));
        assert!(trim_on_seam(&along, SurfParamType::U, 0.0));
        assert!(!trim_on_seam(&along, SurfParamType::V, 0.0));
        let mut invalid =
            Line::from_points(Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 1.0, 0.0), 2);
        invalid.make_nurb().unwrap();
        invalid.set_analytic_domain(Extent1d::from_min_max(0.0, f64::INFINITY));
        assert!(invalid.natural_interval().max().is_finite());
        assert!(!trim_on_seam(&Curve::from(invalid), SurfParamType::U, 0.0));
        let spline = |x: [f64; 3], weights: [f64; 3]| {
            Curve::from(BSplineCurve::from_nurb(
                NurbCurve::new(
                    x.into_iter()
                        .zip(weights)
                        .enumerate()
                        .map(|(i, (x, w))| CPoint::new(x, i as f64, 0.0, w))
                        .collect(),
                    2,
                    vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                )
                .unwrap(),
                2,
                false,
            ))
        };
        let rational = spline([0.5, 1.0, 0.5], [1.0, 2.0, 1.0]);
        assert!(trim_on_seam(&rational, SurfParamType::U, 0.5));
        // x(t)=(2t-1)^2 touches the seam only at the interior midpoint.
        let touching = spline([1.0, -1.0, 1.0], [NOW; 3]);
        assert!(!trim_on_seam(&touching, SurfParamType::U, 0.0));
        let crossing = spline([-1.0, 0.0, 1.0], [NOW; 3]);
        assert!(!trim_on_seam(&crossing, SurfParamType::U, 0.0));
        // The rounded product equals the stored coefficient, but the exact
        // product of the stored doubles does not. It cannot prove identity.
        let rounded = spline([0.1 * 0.3; 3], [0.3; 3]);
        assert!(!trim_on_seam(&rounded, SurfParamType::U, 0.1));
        let mixed = spline([0.5, 1.0, 0.5], [NOW, 2.0, NOW]);
        assert!(!trim_on_seam(&mixed, SurfParamType::U, 0.5));
    }

    #[test]
    fn seam_segments_must_cover_the_whole_trim() {
        use crate::curve::line::Line;
        use crate::nurbs::crv_basic::Curve as NurbCurve;
        use crate::nurbs::math::{CPoint, NOW, NOZ};

        let k = Kernel::default();
        let lines = [0.0, 1.0].map(|u| {
            Curve::from(Line::from_points(
                Point3::new(u, -1.0, 0.0),
                Point3::new(u, 2.0, 0.0),
                3,
            ))
        });
        let span = covered_seam_span(&lines, SurfParamType::U).unwrap();
        let boundary = SeamBoundary {
            lines,
            fixed: [0.0, 1.0],
            direction: SurfParamType::U,
            span,
        };
        let outside = Curve::from(Line::from_points(
            Point3::new(-0.5, 10.0, 0.0),
            Point3::new(0.5, 10.0, 0.0),
            3,
        ));
        // It crosses u=0 beyond the finite segment. Segment disjointness alone
        // cannot exclude a crossing of the infinite parameter-domain side.
        assert!(boundary.lines[0]
            .proved_disjoint(
                &k,
                boundary.lines[0].natural_interval(),
                &outside,
                outside.natural_interval()
            )
            .unwrap());
        assert!(!boundary
            .separates_trim(&k, &outside, outside.natural_interval())
            .unwrap());
        let clear = Curve::from(Line::from_points(
            Point3::new(0.25, 0.25, 0.0),
            Point3::new(0.75, 0.75, 0.0),
            3,
        ));
        assert!(boundary
            .separates_trim(&k, &clear, clear.natural_interval())
            .unwrap());
        let clear_2d = BSplineCurve::from_nurb(
            NurbCurve::new(
                vec![
                    CPoint::new(0.25, 0.25, NOZ, NOW),
                    CPoint::new(0.75, 0.75, NOZ, NOW),
                ],
                1,
                vec![0.0, 0.0, 1.0, 1.0],
            )
            .unwrap(),
            2,
            false,
        );
        let clear_2d = Curve::from(clear_2d);
        assert!(boundary
            .separates_trim(&k, &clear_2d, clear_2d.natural_interval())
            .unwrap());
        let raised = Curve::from(Line::from_points(
            Point3::new(-0.5, 0.5, 1.0),
            Point3::new(0.5, 0.5, 1.0),
            3,
        ));
        // UV uses x,y only: separation on a stored z cannot excuse u=0.
        assert!(boundary.lines[0]
            .proved_disjoint(
                &k,
                boundary.lines[0].natural_interval(),
                &raised,
                raised.natural_interval()
            )
            .unwrap());
        assert!(!boundary
            .separates_trim(&k, &raised, raised.natural_interval())
            .unwrap());
        // The same UV definition over this edge interval has u in [1/4,1/2].
        assert!(boundary
            .separates_trim(&k, &raised, Extent1d::from_min_max(0.75, 1.0))
            .unwrap());
    }

    #[test]
    fn raw_seam_touches_use_their_original_edge_verdicts() {
        use crate::intersect::curve_class::p1::TouchData;
        use crate::topology::brep::p1::HealLoopHandle;
        use crate::topology::{Loop, LoopId, LoopuseId};

        let k = Kernel::default();
        let mut b = Brep::new();
        let shell = b.add_shell().unwrap();
        let f = b.add_face(shell).unwrap();
        let l = b
            .add_loop_record(Loop {
                face: f,
                loopuse: Some(LoopuseId::from_index(0)),
                edges: Vec::new(),
            })
            .unwrap();
        assert_eq!(l, LoopId::from_index(0));
        b.add_loopuse_record(Loopuse {
            loop_: Some(l),
            start: LoopuseStart::Edgeuse(None),
            ..Loopuse::default()
        })
        .unwrap();
        let objects = BrepSeamObjects::<HealLoopHandle, _>::new(&k, &b, f).unwrap();
        let safe = HealLoopHandle::from_topology(EntityRef::Edge(EdgeId::from_index(0))).unwrap();
        let crossing =
            HealLoopHandle::from_topology(EntityRef::Edge(EdgeId::from_index(1))).unwrap();
        let curve = HealLoopHandle::temporary(0, ClassObjectKind::Curve).unwrap();
        let mut class = CurveClassification::with_curve_interval(
            &k,
            curve,
            Extent1d::from_min_max(0.0, 1.0),
            k.tolerances.zone_tol_3d,
        );
        class
            .at_mut(0)
            .unwrap()
            .start
            .set_class_object(PointClassType::Edge, Some(safe));
        class
            .at_mut(0)
            .unwrap()
            .end
            .set_class_object(PointClassType::Edge, Some(crossing));
        let touch = |index| TouchData {
            connected_to: Some(HealLoopHandle::from_loop(l)),
            loop_dir: CrvDirOnFaceType::In,
            loop_index: 0,
            param: index as f64,
            pt_classify_index: index,
            pt_classify: None,
        };
        let mut excludes = |edge| Ok(edge == Some(safe));
        assert!(!touches_seam_boundary(&objects, &class, &[touch(0)], &mut excludes).unwrap());
        // Both touches connect to the same loop: the safe edge cannot excuse
        // the other edge, named by the first interval's end classification.
        assert!(
            touches_seam_boundary(&objects, &class, &[touch(0), touch(1)], &mut excludes).unwrap()
        );
        assert!(
            touches_seam_boundary(&objects, &class, &[touch(u64::MAX)], &mut excludes).unwrap()
        );
        let vertex =
            HealLoopHandle::from_topology(EntityRef::Vertex(VertexId::from_index(0))).unwrap();
        class
            .at_mut(0)
            .unwrap()
            .start
            .set_class_object(PointClassType::Vertex, Some(vertex));
        assert!(touches_seam_boundary(&objects, &class, &[touch(0)], &mut excludes).unwrap());
    }

    /// The face surface's handle in the line solve of
    /// [`a_line_lying_on_a_cylinders_side_is_its_range_not_a_failure`]: its natural (u, v) domain.
    #[derive(Clone, Copy, Debug, PartialEq)]
    struct SideHandle(Extent2d);

    impl SolutionObject for SideHandle {
        fn kind(&self) -> crate::geom::solution_array::ObjectKind {
            crate::geom::solution_array::ObjectKind::Surface
        }
        fn natural_uv_domain(&self) -> Option<Extent2d> {
            Some(self.0)
        }
    }

    /// A line lying on a face's surface (a ruling of a cylinder's side, here through (3, 4) on the
    /// radius-5 cylinder about +Z, z 0..10, and on its seam through (5, 0)) is the surface's range
    /// solution, which the face then keeps where it classifies to the face. The surface's
    /// coincidence check solves for a point on the face's own surface, whose face it reaches
    /// through the caller holding the face, as upstream's surface reaches its face: the answer is
    /// no single place (no `SingleValue`) and never a failure of the face binding.
    #[test]
    fn a_line_lying_on_a_cylinders_side_is_its_range_not_a_failure() {
        let mut k = Kernel::default();
        let mut b =
            crate::primitive::api_primitives::create_cylinder(&mut k, Point3::ZERO, 5.0, 10.0)
                .unwrap();
        let side = crate::topology::brep::p1::faces(&b, None)
            .unwrap()
            .into_iter()
            .find(|f| {
                matches!(
                    crate::topology::face::surface(&b, *f)
                        .unwrap()
                        .map(Surface::kind),
                    Some(crate::surface::surface::SurfaceKind::Cone(_))
                )
            })
            .unwrap();
        let s = crate::topology::face::surface(&b, side).unwrap().unwrap();
        let handle = SideHandle(s.natural_uv_domain_with_nurb(&k).unwrap());
        let domain = crate::topology::face::uv_domain(&b, side).unwrap();
        let tol = crate::topology::face::tolerance(&b, side).unwrap();
        for through in [Point3::new(3.0, 4.0, 5.0), Point3::new(5.0, 0.0, 5.0)] {
            let solutions = global_line_intersect(
                &k,
                &mut b,
                side,
                handle,
                &domain,
                through,
                Vec3::Z,
                None,
                false,
                tol,
            );
            let solutions = match solutions {
                Ok(s) => s,
                Err(e) => panic!("through {through:?}: {e:?}"),
            };
            // a ruling on the seam is also the face's boundary edge: the face solve may leave
            // it to the edge solves, so only a ruling inside the face must be the range
            assert!(
                through.y == 0.0
                    || solutions
                        .as_slice()
                        .iter()
                        .any(|s| s.solution_type == SolutionType::RangeOfValues),
                "through {through:?}: the ruling must come back as a range: {solutions:?}"
            );
            assert!(
                solutions
                    .as_slice()
                    .iter()
                    .all(|s| s.solution_type != SolutionType::SingleValue),
                "through {through:?}: {solutions:?}"
            );
        }
    }

    /// One line of the solution types and their line parameters (`parameters[0]`).
    fn line_solutions(solutions: &[crate::geom::solution_array::Solution<SideHandle>]) -> String {
        if solutions.is_empty() {
            return "none".to_string();
        }
        solutions
            .iter()
            .map(|sol| match sol.solution_type {
                SolutionType::RangeOfValues => format!(
                    "RangeOfValues({}..{})",
                    sol.start.parameters[0], sol.end.parameters[0]
                ),
                other => format!("{other:?}({})", sol.start.parameters[0]),
            })
            .collect::<Vec<_>>()
            .join(", ")
    }

    /// A near-axial line through a cylinder's seam is one point on the side, not a range and not
    /// nothing.
    ///
    /// Radius 20, height 40, axis +Z, base at the origin (`create_cylinder`). Closed form: on
    /// x^2 + y^2 = 400 the line (20 + t sin phi, 0, 20 + t cos phi) meets the infinite cylinder
    /// at t = 0 and at t = -40/sin phi. t = 0 is on the side (z = 20). The other root has
    /// |t| = 40/|sin phi|, which for phi <= 1e-3 is at least about 40000, so z is far outside
    /// [0, 40]. The finite side therefore meets the line once, at t = 0: a
    /// `SolutionType::SingleValue` whose line parameter is that t. A `RangeOfValues` alone is
    /// the line lying on the face, which is not a meeting. The same line rotated 33 degrees off
    /// the seam, through (20 cos 33 degrees, 20 sin 33 degrees, 20) in direction
    /// (sin phi cos 33 degrees, sin phi sin 33 degrees, cos phi), is that same single meeting.
    #[test]
    fn a_near_axial_line_through_a_cylinders_seam_is_a_point() {
        let mut k = Kernel::default();
        let mut b =
            crate::primitive::api_primitives::create_cylinder(&mut k, Point3::ZERO, 20.0, 40.0)
                .unwrap();
        let sides: Vec<_> = crate::topology::brep::p1::faces(&b, None)
            .unwrap()
            .into_iter()
            .filter(|f| {
                matches!(
                    crate::topology::face::surface(&b, *f)
                        .unwrap()
                        .map(Surface::kind),
                    Some(crate::surface::surface::SurfaceKind::Cone(c)) if c.is_cylinder()
                )
            })
            .collect();
        assert_eq!(sides.len(), 1, "one cylindrical side: {sides:?}");
        let side = sides[0];
        let s = crate::topology::face::surface(&b, side).unwrap().unwrap();
        let handle = SideHandle(s.natural_uv_domain_with_nurb(&k).unwrap());
        let domain = crate::topology::face::uv_domain(&b, side).unwrap();
        let tol = crate::topology::face::tolerance(&b, side).unwrap();
        // (place, azimuth off the +X seam in degrees, tilt phi off +Z in radians).
        let cases: [(&str, f64, f64); 9] = [
            ("seam", 0.0, 1e-6),
            ("seam", 0.0, 5e-6),
            ("seam", 0.0, 1e-4),
            ("seam", 0.0, 1e-3),
            ("off seam", 33.0, 1e-7),
            ("off seam", 33.0, 1e-6),
            ("off seam", 33.0, 5e-6),
            ("off seam", 33.0, 1e-4),
            ("off seam", 33.0, 1e-3),
        ];
        let mut report = Vec::new();
        let mut failed = false;
        for (place, azimuth_deg, phi) in cases {
            let azimuth = azimuth_deg.to_radians();
            let (sin_a, cos_a) = det::sin_cos(azimuth);
            let (sin_p, cos_p) = det::sin_cos(phi);
            let through = Point3::new(20.0 * cos_a, 20.0 * sin_a, 20.0);
            let direction = Vec3::new(sin_p * cos_a, sin_p * sin_a, cos_p);
            let line = match global_line_intersect(
                &k, &mut b, side, handle, &domain, through, direction, None, false, tol,
            ) {
                Err(error) => {
                    failed = true;
                    format!("FAIL {place} phi={phi:.1e}: error {error:?}")
                }
                Ok(solutions) => {
                    let described = line_solutions(solutions.as_slice());
                    let kept = solutions.as_slice().iter().any(|sol| {
                        sol.solution_type == SolutionType::SingleValue
                            && sol.start.parameters[0].abs() <= 1e-6
                    });
                    if !kept {
                        failed = true;
                    }
                    format!(
                        "{} {place} phi={phi:.1e}: {described}",
                        if kept { "PASS" } else { "FAIL" }
                    )
                }
            };
            report.push(line);
        }
        assert!(
            !failed,
            "a near-axial line through a cylinder seam is a point:\n{}",
            report.join("\n")
        );
    }

    #[test]
    fn zero_alloc_getters_match_loopuse_walks_for_large_and_multi_loop_faces() {
        use crate::primitive::api_curves::create_line_segment;
        use crate::primitive::api_trim_ops::create_planar_faces;

        let mut k = Kernel::default();
        // 24-gon outer loop (>16 edges -> exercises BTreeSet dedup switch) plus 2 square holes.
        let mut curves = Vec::new();
        let n = 24usize;
        for i in 0..n {
            let a0 = 2.0 * core::f64::consts::PI * (i as f64) / (n as f64);
            let a1 = 2.0 * core::f64::consts::PI * (((i + 1) % n) as f64) / (n as f64);
            let (s0, c0) = det::sin_cos(a0);
            let (s1, c1) = det::sin_cos(a1);
            curves.push(Curve::from(
                create_line_segment(
                    Point3::new(50.0 * c0, 50.0 * s0, 0.0),
                    Point3::new(50.0 * c1, 50.0 * s1, 0.0),
                )
                .unwrap(),
            ));
        }
        for (cx, cy) in [(-15.0, 0.0), (15.0, 0.0)] {
            let pts = [
                Point3::new(cx - 3.0, cy - 3.0, 0.0),
                Point3::new(cx + 3.0, cy - 3.0, 0.0),
                Point3::new(cx + 3.0, cy + 3.0, 0.0),
                Point3::new(cx - 3.0, cy + 3.0, 0.0),
                Point3::new(cx - 3.0, cy - 3.0, 0.0),
            ];
            for w in pts.windows(2) {
                curves.push(Curve::from(create_line_segment(w[0], w[1]).unwrap()));
            }
        }
        let b = create_planar_faces(&mut k, &curves).unwrap();
        let f = b.face_list()[0];
        let lus = upward_loopuses(&b, f, false, None).unwrap();
        assert_eq!(lus.len(), 3);

        let expected_edges: Vec<EdgeId> = lus
            .iter()
            .flat_map(|&lu| loopuse::edges(&b, lu, None).unwrap())
            .map(Option::unwrap)
            .collect();
        let expected_verts: Vec<VertexId> = lus
            .iter()
            .flat_map(|&lu| loopuse::vertices(&b, lu, None).unwrap())
            .map(Option::unwrap)
            .collect();
        let expected_eus: Vec<EdgeuseId> = lus
            .iter()
            .flat_map(|&lu| loopuse::edgeuses(&b, lu, None, None).unwrap())
            .collect();
        let expected_vus: Vec<VertexuseId> = lus
            .iter()
            .flat_map(|&lu| loopuse::vertexuses(&b, lu, None).unwrap())
            .map(Option::unwrap)
            .collect();

        assert_eq!(edges(&b, f, None, false, None).unwrap(), expected_edges);
        assert_eq!(vertices(&b, f, None, false, None).unwrap(), expected_verts);
        assert_eq!(upward_edgeuses(&b, f, false, None).unwrap(), expected_eus);
        assert_eq!(upward_vertexuses(&b, f, false, None).unwrap(), expected_vus);
    }

    #[test]
    fn filtered_getters_match_loopuse_filter_calls_on_corrupt_loops() {
        use crate::primitive::api_curves::create_line_segment;
        use crate::primitive::api_trim_ops::create_planar_faces;
        use core::cell::Cell;

        let mut k = Kernel::default();
        let pts = [
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(10.0, 0.0, 0.0),
            Point3::new(10.0, 10.0, 0.0),
            Point3::new(0.0, 10.0, 0.0),
            Point3::new(0.0, 0.0, 0.0),
        ];
        let curves: Vec<Curve> = pts
            .windows(2)
            .map(|w| Curve::from(create_line_segment(w[0], w[1]).unwrap()))
            .collect();
        let b = create_planar_faces(&mut k, &curves).unwrap();
        let f = b.face_list()[0];
        let lu = upward_loopuses(&b, f, false, None).unwrap()[0];
        let eus = loopuse::edgeuses(&b, lu, None, None).unwrap();

        // Missing edge on the 2nd edgeuse: filter must only run once per valid edge, never
        // twice via a fallback restart.
        let mut b_missing_edge = b.clone_standing_for_self().unwrap();
        b_missing_edge.edgeuse_mut(eus[1]).unwrap().edge = None;
        let face_calls = Cell::new(0usize);
        let lu_calls = Cell::new(0usize);
        let _ = edges(
            &b_missing_edge,
            f,
            Some(&|_| {
                face_calls.set(face_calls.get() + 1);
                true
            }),
            false,
            None,
        );
        let _ = loopuse::edges(
            &b_missing_edge,
            lu,
            Some(&|_| {
                lu_calls.set(lu_calls.get() + 1);
                true
            }),
        );
        assert_eq!(face_calls.get(), lu_calls.get());

        // Broken CCW chain: filter must never be invoked before chain validation fails.
        let mut b_open = b.clone_standing_for_self().unwrap();
        b_open.edgeuse_mut(eus[1]).unwrap().ccw = Some(eus[1]);
        let face_v_calls = Cell::new(0usize);
        let lu_v_calls = Cell::new(0usize);
        assert!(vertices(
            &b_open,
            f,
            Some(&|_| {
                face_v_calls.set(face_v_calls.get() + 1);
                true
            }),
            false,
            None,
        )
        .is_err());
        assert!(loopuse::vertices(
            &b_open,
            lu,
            Some(&|_| {
                lu_v_calls.set(lu_v_calls.get() + 1);
                true
            }),
        )
        .is_err());
        assert_eq!(face_v_calls.get(), 0);
        assert_eq!(face_v_calls.get(), lu_v_calls.get());
    }

    #[test]
    fn can_defer_missing_seam_rejects_missing_nurb_bspline_and_struts() {
        use crate::nurbs::b_spline_curve::BSplineCurve;
        use crate::primitive::api_curves::create_line_segment;
        use crate::primitive::api_trim_ops::create_planar_faces;

        let mut k = Kernel::default();
        let pts = [
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(10.0, 0.0, 0.0),
            Point3::new(10.0, 10.0, 0.0),
            Point3::new(0.0, 10.0, 0.0),
            Point3::new(0.0, 0.0, 0.0),
        ];
        let curves: Vec<Curve> = pts
            .windows(2)
            .map(|w| Curve::from(create_line_segment(w[0], w[1]).unwrap()))
            .collect();
        let mut b = create_planar_faces(&mut k, &curves).unwrap();
        let f = b.face_list()[0];
        crate::topology::face::p3::create_uv_trim_curves(&k, &mut b, f, false, None).unwrap();
        let lu = upward_loopuses(&b, f, false, None).unwrap()[0];
        let eus = loopuse::edgeuses(&b, lu, None, None).unwrap();
        let eu1 = eus[0];
        let e1 = b.edgeuse(eu1).unwrap().edge.unwrap();
        let vu = b.edgeuse(eu1).unwrap().vertexuse.unwrap();
        let v = b.vertexuse(vu).unwrap().vertex.unwrap();
        let eu1_param = b.edge(e1).unwrap().interval.min();

        // Clean planar corner with linear edges and cached trims can defer.
        assert!(can_defer_missing_seam(
            &k, &b, f, v, eu1, e1, eu1_param, true
        ));

        // Replacing edge 1's 3D curve with a NURB-less B-spline must disable deferral so the
        // eager seam check propagates the missing-NURB tangent evaluation error.
        let mut b_no_nurb = b.clone_standing_for_self().unwrap();
        b_no_nurb.edge_mut(e1).unwrap().curve = Some(Curve::from(BSplineCurve::new(3)));
        assert!(!can_defer_missing_seam(
            &k, &b_no_nurb, f, v, eu1, e1, eu1_param, true
        ));

        // Strut corner (`radial(eu1) == Some(eu_cw)`) must also disable deferral.
        let mut b_strut = b.clone_standing_for_self().unwrap();
        let eu_cw = b_strut.edgeuse(eu1).unwrap().cw.unwrap();
        b_strut.edgeuse_mut(eu_cw).unwrap().edge = Some(e1);
        b_strut.edge_mut(e1).unwrap().edgeuses = vec![eu1, eu_cw];
        assert_eq!(eu1::radial(&b_strut, eu1).unwrap(), Some(eu_cw));
        assert!(!can_defer_missing_seam(
            &k, &b_strut, f, v, eu1, e1, eu1_param, true
        ));
    }

    #[test]
    fn assert_test_face37_indexed_matches_unindexed_multi_hole_valid_nested_and_unbounded() {
        use crate::geom::axis2_placement::Axis2Placement;
        use crate::primitive::api_curves::create_line_segment;
        use crate::primitive::api_trim_ops::create_planar_faces;
        use std::collections::BTreeSet;

        let mut k = Kernel::default();
        // Outer square [0, 100]^2 + 4x4 = 16 disjoint inner holes (> threshold 8).
        let mut curves = Vec::new();
        let add_rect = |curves: &mut Vec<Curve>, x0: f64, y0: f64, x1: f64, y1: f64| {
            let pts = [
                Point3::new(x0, y0, 0.0),
                Point3::new(x1, y0, 0.0),
                Point3::new(x1, y1, 0.0),
                Point3::new(x0, y1, 0.0),
                Point3::new(x0, y0, 0.0),
            ];
            for w in pts.windows(2) {
                curves.push(Curve::from(create_line_segment(w[0], w[1]).unwrap()));
            }
        };
        add_rect(&mut curves, 0.0, 0.0, 100.0, 100.0);
        for ix in 0..4 {
            for iy in 0..4 {
                let cx = 12.5 + 25.0 * f64::from(ix);
                let cy = 12.5 + 25.0 * f64::from(iy);
                add_rect(&mut curves, cx - 5.0, cy - 5.0, cx + 5.0, cy + 5.0);
            }
        }
        let mut base = create_planar_faces(&mut k, &curves).unwrap();
        let f = base.face_list()[0];
        crate::topology::brep::p2::create_missing_uv_trim_curves(&k, &mut base).unwrap();
        let loops = super::super::p2::loops(&base, f, false, None).unwrap();
        assert_eq!(loops.len(), 17);

        let check_both = |b: &Brep, expected: bool, label: &str| {
            let k_fast = Kernel {
                memoize_curve_caches: true,
                ..Kernel::default()
            };
            let mut b_fast = b.clone_standing_for_self().unwrap();
            let r_fast = assert_test_face37(&k_fast, &mut b_fast, f).unwrap();

            let k_full = Kernel {
                memoize_curve_caches: false,
                ..Kernel::default()
            };
            let mut b_full = b.clone_standing_for_self().unwrap();
            let r_full = assert_test_face37(&k_full, &mut b_full, f).unwrap();

            assert_eq!(r_fast, expected, "{label} (indexed)");
            assert_eq!(r_full, expected, "{label} (unindexed)");
        };

        // 1. All 16 holes disjoint -> pass.
        check_both(&base, true, "disjoint 16 holes");

        // 2. Drop UV trims on hole #12 -> exercises unbounded hull + mid-walk stale refresh.
        let mut missing_trims = base.clone_standing_for_self().unwrap();
        for eu in loopuse::loop_edgeuses(&missing_trims, loops[12]).unwrap() {
            missing_trims.edgeuse_mut(eu).unwrap().uv_trim_curve = None;
            if let Some(m) = eu1::mate(&missing_trims, eu).unwrap() {
                missing_trims.edgeuse_mut(m).unwrap().uv_trim_curve = None;
            }
        }
        check_both(&missing_trims, true, "missing trims on hole 12");

        // 3. Shrink & shift hole #15 strictly inside hole #14 -> fail identically.
        let mut nested = base.clone_standing_for_self().unwrap();
        let center_of = |b: &Brep, l: LoopId| {
            let mut sx = 0.0;
            let mut sy = 0.0;
            let mut n = 0usize;
            for v in loopuse::loop_vertices(b, l).unwrap().into_iter().flatten() {
                let p = b.vertex(v).unwrap().point;
                sx += p.x;
                sy += p.y;
                n += 1;
            }
            (sx / n as f64, sy / n as f64)
        };
        let (cx14, cy14) = center_of(&nested, loops[14]);
        let (cx15, cy15) = center_of(&nested, loops[15]);
        let scale = 0.4;
        let eus15 = loopuse::loop_edgeuses(&nested, loops[15]).unwrap();
        let mut moved_verts = BTreeSet::new();
        for &eu in &eus15 {
            let e = eu1::edge(&nested, eu).unwrap().unwrap();
            for v in nested.edge(e).unwrap().vertices {
                if moved_verts.insert(v) {
                    let p = nested.vertex(v).unwrap().point;
                    let nx = cx14 + (p.x - cx15) * scale;
                    let ny = cy14 + (p.y - cy15) * scale;
                    nested.vertex_mut(v).unwrap().point = Point3::new(nx, ny, p.z);
                }
            }
        }
        for &eu in &eus15 {
            let e = eu1::edge(&nested, eu).unwrap().unwrap();
            let [v0, v1] = nested.edge(e).unwrap().vertices;
            let p0 = nested.vertex(v0).unwrap().point;
            let p1 = nested.vertex(v1).unwrap().point;
            let seg = Curve::from(create_line_segment(p0, p1).unwrap());
            let ivl = seg.natural_interval();
            let edge_rec = nested.edge_mut(e).unwrap();
            edge_rec.curve = Some(seg);
            edge_rec.interval = ivl;
            for u in nested.edge(e).unwrap().edgeuses.clone() {
                nested.edgeuse_mut(u).unwrap().uv_trim_curve = None;
            }
        }
        // Keep hole #14's UV trims while hole #15 rebuilds inside it.
        let _ = Axis2Placement::IDENTITY;
        check_both(&nested, false, "hole 15 nested inside hole 14");

        // 4. Non-finite UV trim control point on hole #14 (forces unbounded hull) with hole #15
        //    still nested inside hole #14 -> both indexed & unindexed agree.
        let mut with_nan = nested.clone_standing_for_self().unwrap();
        crate::topology::brep::p2::create_missing_uv_trim_curves(&k, &mut with_nan).unwrap();
        let eu14 = loopuse::loop_edgeuses(&with_nan, loops[14]).unwrap()[0];
        if let Some(trim) = with_nan.edgeuse_mut(eu14).unwrap().uv_trim_curve.as_mut() {
            if let crate::curve::curve::CurveKind::BSpline(bs) = trim.kind_mut() {
                if let Some(nurb) = bs.nurb.as_mut() {
                    if let Some(cp) = nurb.cpts_mut().first_mut() {
                        cp.x = f64::NAN;
                    }
                }
            }
        }
        let k_fast = Kernel {
            memoize_curve_caches: true,
            ..Kernel::default()
        };
        let mut b_fast = with_nan.clone_standing_for_self().unwrap();
        let r_fast = assert_test_face37(&k_fast, &mut b_fast, f).unwrap();
        let k_full = Kernel {
            memoize_curve_caches: false,
            ..Kernel::default()
        };
        let mut b_full = with_nan.clone_standing_for_self().unwrap();
        let r_full = assert_test_face37(&k_full, &mut b_full, f).unwrap();
        assert_eq!(r_fast, r_full, "NaN hull parity");
    }
}
