//! `SmFace`, part 3: loop orientation, UV trim curve creation, the face/face
//! intersection, degeneracy and lamina tests, composite boundary curves, tolerance
//! setting and change notification.
//!
//! Upstream: `source/SMLib/src/SmFace.cpp`, `source/SMLib/inc/SmFace.h`.
//!
//! | Rust                                         | Upstream                                  |
//! |----------------------------------------------|-------------------------------------------|
//! | [`compute_loop_orientation`], [`compute_loop_orientation_3d`] | `SmFace::ComputeLoopOrientation` |
//! | [`create_composites`], [`create_composites_with_edges`] | `SmFace::CreateComposites` |
//! | [`create_uv_trim_curves`], [`create_uv_trim_curves_notified`], [`UvTrimCurveGaps`] | `SmFace::CreateUVTrimCurves` |
//! | [`face_intersect`], [`FaceIntersectOptions`], [`FaceIntersection`], [`IntersectObject`] | `SmFace::FaceIntersect` |
//! | [`notify`]                                   | `SmFace::Notify`                          |
//! | [`set_tolerance`]                            | `SmFace::SetTolerance` (`SM_USE_OLDTOL`)  |
//! | [`is_degenerate`]                            | `SmFace::IsDegenerate`                    |
//! | [`is_closed_surface_with_vertex_loops`]      | `SmFace::IsClosedSurfaceWithVertexLoops`  |
//! | [`is_lamina`]                                | `SmFace::IsLamina`                        |
//! | [`has_consecutive_lamina_edges`]             | `SmFace::HasConsecutiveLaminaEdges`       |
//! | [`has_lamina_edge`]                          | `SmFace::HasLaminaEdge` (CO-PORTED in `topology.topology_traverser`, re-exported) |
//!
//! Deviations:
//! - **UV trim curve edit notifications.** Only the end point moves of
//!   `sm_FixUVTrimCurves` notify ([`create_uv_trim_curves_notified`], through the
//!   caller's [`NotifyEnv`]); `SmBSplineCurve::EditParameterization` of the curves
//!   `SmSurface::DropIsoCurve` builds notifies nobody (no edge use owns them yet, so no
//!   change tracker records it).
//! - **Object model.** A face is a record in the [`Brep`]'s arenas; the methods are free
//!   functions taking the B-rep and the face's id. Out-parameters are return values.
//!   Where upstream dereferences null (a face without surface, an edge without curve, an
//!   edge use without vertex use or clockwise neighbour, `GetLast` of an empty array, an
//!   uninitialised `SmPoint2d`) the port returns [`SolidError::InvalidInput`]. `SER` /
//!   `NER` returns are the callee's error or [`SolidError::Upstream`] `SM_ERR`.
//! - **`SmFace::GetEdges`** with default arguments is the co-ported
//!   `topology_traverser::face_edges`; `GetEdges(.., TRUE)` (outer loop only),
//!   `GetUpwardLoopuses`, `GetUpwardEdgeuses`, `GetUpwardVertexuses` (default arguments)
//!   and `GetBrep` call `topology::face::p4`.
//! - **The UV loop's orientation** (not upstream; #15107). `ComputeLoopOrientation`'s
//!   UV path decides from the sign of the trims' loop's certified signed area
//!   ([`crate::mass::loop_area`]), not from `ComputeProjectedLoopOrientation`'s sampled
//!   polygon area against its box (a thin loop far from the origin, whose area is far
//!   below its box's, came out zero area). An undecided sign, a failure, or a trim with
//!   no NURBS form falls through to the 3D walk, as upstream's `Unknown` and failures
//!   do; on this path `uv_bounds` still receives the samples of upstream's walk.
//! - **Statuses.** `sm_AreConnected` and `IsDegenerate` of a
//!   curve return values. Passed on as the fork does where upstream ignores them
//!   (WR-663, tangency-labs/smlib 6997962): the `Trim`, `EvaluatePoint` and
//!   `Point3DClassify` calls of `FaceIntersect` and the `sm_FixUVTrimCurves` of
//!   `CreateUVTrimCurves`. Ignored as upstream: the `NormalizedEvaluate` /
//!   `Evaluate1stDerivatives` / `PointClassify` of the quick check, the
//!   `InsertTopologyIntersections` of `IsDegenerate` and the `SetUVTrimCurve` of
//!   `CreateUVTrimCurves`; [`SolidError::Unported`] always propagates. `CreateUVTrimCurves` reads the face domain, the surface poles and the
//!   natural domain before clearing the surface owner, as upstream.
//! - **`FaceIntersect`'s classifications.** With lent B-reps ([`FaceBreps::One`] /
//!   [`FaceBreps::Two`]) both `CurveOnClassify` calls run on the faces' own B-reps
//!   ([`crate::query::face::p2::curve_on_classify_mut`]), so their lazy edits stay on
//!   them in upstream order; as queries they keep the kept face caches. So do the
//!   touching points' `Point3DClassify` calls. Every caller lends the B-reps: there is no
//!   shared variant, so nothing classifies on a copy.
//! - **`ComputeLoopOrientation`** walks with a copy of the face surface. The anonymous
//!   `SmLoopOrientationSample` / `SmLoopOrientationSampler` helpers are the private
//!   `LoopOrientationSample` / `LoopOrientationSampler`; a sampling or refinement `FALSE`
//!   with a failing status is the error, with a successful one `Unknown`. A loop use of
//!   edge type without edge uses reaches `GetLast` of an empty array on the UV path
//!   (UB-189) and returns [`SolidError::InvalidInput`].
//! - **`CreateUVTrimCurves`** takes the optional UV curves and their orientations as one
//!   argument (upstream requires both or neither). The surface owner is cleared and
//!   restored around the walk ([`face2::RescueSurfaceOwner`]), also on errors, and the
//!   scope is recorded on the B-rep ([`Brep::begin_surface_owner_cleared`]): a nested
//!   `smsurf_GetSurfaceCache` of the face's surface (an edge use's `EvaluateBinormal`)
//!   then builds no face trim and does not create the face's UV trim curves itself,
//!   as upstream, whose surface has no face meanwhile. A chosen
//!   candidate curve is moved out of its slot; unused candidates stay with the caller
//!   (upstream deletes them).
//! - **`FaceIntersect`** returns its outputs in [`FaceIntersection`] (the optional ones
//!   when asked for in [`FaceIntersectOptions`]). Its classifications refer to the
//!   surface/surface intersection curves by index ([`IntersectObject::Curve`]); with
//!   `want_cc_curves` (or any classification array) those curves are returned. The coincidence solutions of
//!   `IsDegenerate` name the curves by a handle carrying their natural interval; the
//!   objects are then switched to the edges, as upstream. All returned curves are owned
//!   (upstream hands out deleted ones through `pOptCC3DCrvs` without classification
//!   arrays, UB-193). Outputs are return values, so upstream's quirk that
//!   `pOptThisCCUVCrvs` / `pOptOtherCCUVCrvs` are never reset (they append to the
//!   caller's arrays) has no counterpart; in the coincident branch the failing-copy
//!   path replaces all four vectors with the intersector's.
//! - **Caps within the tolerance** (not upstream; WR-79, #2412). `FaceIntersect` takes a
//!   crossing curve whose cap (the region it bounds) lies within `approx_tol_3d` of both
//!   surfaces as a touching point at the cap's centre. `cap_enclosure::enclose_cap` proves
//!   this for supported surface pairs. Unsupported pairs use `cap_centre_within_tolerance`.
//!   Upstream's sphere closed forms collapsed such circles in the intersector itself,
//!   which loses them for every other caller.
//! - **A crossing beside a tangent curve** (not upstream; #15049). A crossing or
//!   near-tangent curve of a face pair that runs beside the pair's tangent curve, with the
//!   surfaces' separation between them within `zone_tol` by the quadratic bound of the
//!   cap rule, is the other edge of the same contact and is dropped
//!   (`crossing_beside_tangent_contact`).
//! - **`Notify`** takes the face surface's trimmed surface cache (if any) for
//!   `SM_NO_PRE_EDIT` (`SmCacheMgr::GetObjectCache(SM_OC_TRIMSRF, ..)` has no counterpart:
//!   B-rep surfaces carry no object cache) and the notification state of
//!   [`edge::NotifyEnv`]. `SE_MSG` for `SM_NO_UNKNOWN` is compiled out.
//! - **Unported callees** return [`SolidError::Unported`]: the curve constructor of
//!   `SmCurveClassification` (`intersect.curve_class_p4`), `SmFace::Point3DClassify`
//!   (`query.face_p1`). `SmEdgeuse::NormalizedEvaluate`
//!   and `GetOrCreateUVTrimCurve` are wired (`topology.edgeuse_p3`; their own unported
//!   callees still return it).
//! - **`IsClosedSurfaceWithVertexLoops`** reads the cached closure when the face
//!   properties name this face and have read its surface ([`FaceProps::has_surface`]):
//!   the properties hold no surface handle to compare with `GetSurface()`.
//! - **Bounds.** `ComputeLoopOrientation`'s refinement recurses at most 20 levels deep
//!   (upstream's own bound) within a budget of 65536 samples; every other loop is over
//!   B-rep arrays or a fixed sample count.

use crate::blend::fillet_section::certificate::NurbsCurve;
use crate::curve::composite_curve::CompositeCurve;
use crate::curve::curve::p2::CRV_ON_SURF_TYPE;
use crate::curve::curve::{Curve, CurveKind};
use crate::error::{ignore_status, ignored, EntityRef, Result, SolidError};
use crate::geom::check_memo;
use crate::geom::content::{ContentId, Digest};
use crate::geom::extent1d::{Extent1d, ExtentPointType};
use crate::geom::extent2d::{Extent2d, SS_UMAX, SS_UMIN, SS_VMAX, SS_VMIN};
use crate::geom::extent3d::Extent3d;
use crate::geom::object::{NotifyOperation, ObjectRef};
use crate::geom::solution_array::{ObjectKind, Solution, SolutionObject, MAX_TREES};
use crate::geom::tol::{xsect_tol3d, xsect_tol_3d_from_zones};
use crate::geom::vector2d::{Point2, Vec2};
use crate::geom::vector3d::sqrt as sm_sqrt;
use crate::heal::face_props::{FaceProps, LoopObject, PropStage, Tri};
use crate::intersect::curve_class::p1::{CurveClassification, SourceReach};
use crate::intersect::curve_class::p5::{ClassGeometryMut, ExtractOptions};
use crate::intersect::point_class::{
    ClassGeometry, ClassObject, ClassObjectKind, PointClassType, PointClassification,
};
use crate::kernel::Kernel;
use crate::mass::loop_area::{loop_area_sign, LoopAreaSign};
use crate::mass::loop_moments::{
    pieces_length, projected_area_sign, sign_cuts, CoordinatePlane, LoopPiece,
};
use crate::math::{Point3, Vec3, EFF_ZERO, PI};
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_curve_n_lib::TrimMode;
use crate::nurbs::b_spline_surface::SurfParamType;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::nurbs::knots::Side;
use crate::query::brep::{BrepFaceServices, FaceCaches, SideObject, SidedFaceServices};
use crate::query::face::p2 as qf2;
use crate::surface::normal_cone::intersection_reach;
use crate::surface::surface::p1::map_to_2d;
use crate::surface::surface::p2::{smos_max, TsectCurveType};
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::Surface;
use crate::surface::trim_srf_cache::TrimSrfCache;
use crate::surface::volume::Volume;
use crate::topology::brep_cache::CacheObject;
use crate::topology::edge::{self, NotifyEnv};
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::edgeuse::p2 as eu2;
use crate::topology::edgeuse::p3 as eu3;
use crate::topology::face::cap_enclosure::{enclose_cap, CapBreps, CapVerdict, PairPatches};
use crate::topology::face::kept_loops::KeptLoops;
use crate::topology::face::p2 as face2;
use crate::topology::loopuse as lu1;
use crate::topology::topology as topo;
use crate::topology::topology_traverser::face_edges;
use crate::topology::vertex;
use crate::topology::vertexuse as vu1;
use crate::topology::{
    Brep, BrepId, EdgeId, EdgeuseId, FaceId, LoopId, LoopuseId, VertexId, VertexuseId,
};
use std::collections::BTreeMap;

pub use crate::topology::topology_traverser::has_lamina_edge;

const OP: &str = "topology::face::p3";

fn null(reason: &'static str) -> SolidError {
    SolidError::invalid_input(OP, reason)
}

// ---- calls into other units (some not ported yet) ---------------------------------------

/// `pEU->NormalizedEvaluate(t, bUV, rPoint, pOptFirstDeriv)` (default
/// `bOkToMakeUVTrimCurve`): the point and, with `want_deriv`, the first derivative.
fn normalized_evaluate(
    k: &Kernel,
    b: &mut Brep,
    eu: EdgeuseId,
    t: f64,
    uv: bool,
    want_deriv: bool,
) -> Result<(Point3, Option<Vec3>)> {
    let r = eu3::normalized_evaluate(k, b, eu, t, uv, want_deriv, true)?;
    Ok((r.point, r.first_deriv))
}

/// `pEU->GetOrCreateUVTrimCurve(rpUVCurve, pdOptDistToSurf)` (default
/// `bOKToMakeUVTrimCurve`, no `pdOptDeviation`; `pdOptDistToSurf` non-null with
/// `want_dist`): the returned status and `*pdOptDistToSurf` (`-1` for an existing curve
/// without a cached gap, and when not asked for). The curve is then
/// [`eu1::uv_trim_curve`].
fn get_or_create_uv_trim_curve(
    k: &Kernel,
    b: &mut Brep,
    eu: EdgeuseId,
    want_dist: bool,
) -> Result<(Result<()>, f64)> {
    let r = eu3::get_or_create_uv_trim_curve(k, b, eu, want_dist, false, true)?;
    Ok((r.status, r.dist_to_surf))
}

/// `GetUpwardLoopuses(sLoopuses)` (default arguments).
fn upward_loopuses(b: &Brep, f: FaceId) -> Result<Vec<LoopuseId>> {
    crate::topology::face::p4::upward_loopuses(b, f, false, None)
}

/// `GetUpwardEdgeuses(sEdgeuses, loops != NULL, loops)`: all with no loops.
fn upward_edgeuses(b: &Brep, f: FaceId, loops: Option<&[LoopId]>) -> Result<Vec<EdgeuseId>> {
    crate::topology::face::p4::upward_edgeuses(b, f, loops.is_some(), loops)
}

/// `GetUpwardVertexuses(sVertexuses, loops != NULL, loops)`: all with no loops.
fn upward_vertexuses(b: &Brep, f: FaceId, loops: Option<&[LoopId]>) -> Result<Vec<VertexuseId>> {
    crate::topology::face::p4::upward_vertexuses(b, f, loops.is_some(), loops)
}

/// `GetEdges(sEdges, NULL, TRUE)`: the edges of the outer loop only.
fn outer_loop_edges(b: &Brep, f: FaceId) -> Result<Vec<EdgeId>> {
    crate::topology::face::p4::edges(b, f, None, true, None)
}

/// `this->GetBrep() ? this->GetBrep()->GetTolerance() : 0.0`.
fn brep_tolerance(b: &Brep, f: FaceId) -> Result<f64> {
    Ok(crate::topology::face::p4::brep(b, f)?.map_or(0.0, Brep::tolerance))
}

/// `new SmCurveClassification(pCurve, sInterval, pUVCurve, sSrcZoneTol3d)`.
fn curve_classification<O: ClassObject>(
    k: &Kernel,
    curve: O,
    interval: &Extent1d,
    uv_curve: Option<O>,
    src_zone_tol_3d: f64,
) -> Result<CurveClassification<O>> {
    // the remaining constructor arguments default: no interval storage, the curve not
    // owned and current, no surfaces, no topology intersector
    CurveClassification::with_curve(
        k,
        &crate::intersect::curve_class::ClassificationInit {
            curve: Some(curve),
            interval: *interval,
            uv_curve,
            src_zone_tol_3d,
            opt_data_size: 0,
            is_curve_owned: false,
            is_curve_current: true,
            surface1: None,
            surface2: None,
            uv_curve2: None,
            ti: None,
        },
    )
}

/// `GetSurface()->CoincidenceCheck(other, tol, rbAreCoincident, rdDist, FALSE, ..)`:
/// whether the surfaces coincide and their largest distance.
fn coincidence_check(
    k: &Kernel,
    surface: &Surface,
    other: &Surface,
    tol: f64,
) -> Result<(bool, f64)> {
    let c = surface.coincidence_check(k, other, tol, false)?;
    Ok((c.are_coincident, c.max_distance))
}

/// `pFace->Point3DClassify(sPoint, tol, TRUE, sPC)` of a face of a B-rep lent mutably
/// (the classification makes the face's trimmed cache and UV trim curves on it): the
/// point's class. A failed classification is returned (upstream ignores its status and
/// reads `SM_PC_UNKNOWN`; the fork passes it on, tangency-labs/smlib 6997962). Also the
/// test of a planar section's touch points
/// ([`crate::topology::brep::planar_section::create_planar_section_curves`]).
pub(crate) fn point_3d_classify(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    point: Point3,
    tol: f64,
) -> Result<PointClassType> {
    let mut pc = PointClassification::<EntityRef>::new(tol);
    crate::query::face::p1::point_3d_classify(
        k,
        b,
        f,
        point,
        tol,
        true,
        &mut pc,
        crate::query::face::p1::Point3dClassifyOptions::default(),
    )?;
    Ok(pc.point_class())
}

/// Whether `point` lies on both `faces`, the second of `other_brep` where that is not the first's,
/// each within its tolerance.
fn lies_on_both(
    k: &Kernel,
    this_brep: &mut Brep,
    other_brep: Option<&mut Brep>,
    faces: [FaceId; 2],
    point: Point3,
    tols: [f64; 2],
) -> Result<bool> {
    let ([f, other], [this_tol, other_tol]) = (faces, tols);
    let this = point_3d_classify(k, this_brep, f, point, this_tol)?;
    let that = point_3d_classify(k, other_brep.unwrap_or(this_brep), other, point, other_tol)?;
    Ok([this, that].iter().all(|class| {
        matches!(
            class,
            PointClassType::Face | PointClassType::Edge | PointClassType::Vertex
        )
    }))
}

// ---- small accessors ----------------------------------------------------------------------

/// Not upstream: how far across itself the intersection curve `curve` of the two faces'
/// surfaces is known over `interval` (docs/booleans.md, "Seams and poles"): the tolerance
/// over the sine of the least angle between the surfaces along it, enclosed
/// ([`intersection_reach`]), or unbounded where none is proved. Read only where it
/// decides something, a face with a seam; a face without one meets the curve at its
/// boundary edges, within both tolerances.
fn intersection_curve_reach(
    k: &Kernel,
    faces: [(&Brep, FaceId); 2],
    curve: &Curve,
    interval: &Extent1d,
    tolerance: f64,
    seams: [Option<bool>; 2],
) -> Result<SourceReach> {
    // (#18705) the faces' seams as found once for the face pair; a face whose edges
    // could not be read is scanned here, failing as before
    let mut seam = false;
    for ((b, f), known) in faces.into_iter().zip(seams) {
        if let Some(known) = known {
            seam = seam || known;
            continue;
        }
        for e in face_edges(b, f)? {
            k.work_counters.add_seam_test();
            seam = seam || edge::face_on_both_sides(b, e, f)?;
        }
    }
    if !seam {
        return Ok(SourceReach::Unbounded);
    }
    let [(b1, f1), (b2, f2)] = faces;
    let reach = intersection_reach(
        k,
        curve,
        interval,
        surface_of(b1, f1)?,
        surface_of(b2, f2)?,
        tolerance,
    )?;
    Ok(reach.map_or(SourceReach::Unbounded, SourceReach::Across))
}

fn surface_of(b: &Brep, f: FaceId) -> Result<&Surface> {
    face2::surface(b, f)?.ok_or_else(|| null("face without surface"))
}

fn edge_curve(b: &Brep, e: EdgeId) -> Result<&Curve> {
    b.edge(e)?
        .curve
        .as_ref()
        .ok_or_else(|| null("edge without curve"))
}

// ---- lamina tests ---------------------------------------------------------------------------

/// `IsLamina`: whether every edge of the face is lamina (`true` for a face without
/// edges).
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id; [`SolidError::InvalidInput`] for missing
/// topology links (those of the edge walk).
pub fn is_lamina(b: &Brep, f: FaceId) -> Result<bool> {
    let edges = face_edges(b, f)?;

    // Check each edge, returning False if any non-lamina edge is found.
    for e in edges {
        if !eu1::edge_is_lamina(b, e)? {
            return Ok(false);
        }
    }

    // arrive here when all face->Edges are lamina
    Ok(true)
}

/// `HasConsecutiveLaminaEdges`: whether two consecutive edges of the outer loop
/// (wrapping from the last to the first) are lamina.
///
/// # Errors
///
/// [`SolidError::Unported`]: `SmFace::GetEdges` of the outer loop (`topology.face_p4`).
pub fn has_consecutive_lamina_edges(b: &Brep, f: FaceId) -> Result<bool> {
    // JGU: taking advantage of GWC 603 updates. Not actually bug 603
    let edges = outer_loop_edges(b, f)?;
    let mut first_edge = false;
    let mut prior_edge = false;

    let Some(&first) = edges.first() else {
        return Ok(false);
    };

    // Check first edge
    if eu1::edge_is_lamina(b, first)? {
        first_edge = true;
        prior_edge = true;
    }

    // Check edges 1 to end
    for &e in edges.iter().skip(1) {
        if eu1::edge_is_lamina(b, e)? {
            if prior_edge {
                // Previous edge was lamina, so 2 in a row
                return Ok(true);
            }
            prior_edge = true;
        } else {
            prior_edge = false; // Reset SmBoolean, since not lamina
        }
    }

    // check first and last edge
    if first_edge && prior_edge {
        return Ok(true);
    }

    // arrive here when adjacent edges not lamina
    Ok(false)
}

// ---- tolerance and notification -----------------------------------------------------------

/// `SetTolerance`: sets the face tolerance to `new_zone_tol_3d` (only when larger with
/// `update_only_if_larger`); with `cascade_to_boundaries`, raises every face edge whose
/// tolerance is below it ([`edge::set_tolerance`] with the same flags). Upstream
/// defaults are `true`, `true`. `new_zone_tol_3d` is upstream's `SmZoneTol3d` argument:
/// a caller passing a plain double converts it first ([`crate::geom::tol::zone_tol3d`]).
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id; those of the edge walk and
/// [`edge::set_tolerance`].
pub fn set_tolerance(
    b: &mut Brep,
    f: FaceId,
    new_zone_tol_3d: f64,
    update_only_if_larger: bool,
    cascade_to_boundaries: bool,
) -> Result<()> {
    // set tolerances - when asked skip shrinking tolerances
    let face = b.face_mut(f)?;
    if !update_only_if_larger || new_zone_tol_3d > face.tolerance {
        face.tolerance = new_zone_tol_3d;
    }
    // the face's surface reads it through GetFace()
    b.sync_face_surface_tolerance(f)?;

    // when asked - make sure Edge->VertexTols at least as big as thie EdgeTol
    if cascade_to_boundaries {
        for e in face_edges(b, f)? {
            if b.edge(e)?.tolerance < new_zone_tol_3d {
                edge::set_tolerance(
                    b,
                    e,
                    new_zone_tol_3d,
                    update_only_if_larger,
                    cascade_to_boundaries,
                )?;
            }
        }
    }
    Ok(())
}

/// Every face of `b` whose tolerance is below the body's (not upstream), raised to it with its
/// edges ([`set_tolerance`], tolerances only grow): the check holds a face's tolerance at the
/// body's or above (`SmBrep` Test #6). A body whose tolerance an offset raised to cover a net it
/// fitted coarser (a runaway fit of an imported loft's offset) keeps its other faces, the ones
/// the operation copied from its input, at the tolerance they had; this states them at the
/// body's. No face of a body whose faces already are is touched.
///
/// # Errors
///
/// Those of the face walk and [`set_tolerance`].
pub fn raise_faces_to_body_tolerance(b: &mut Brep) -> Result<()> {
    let body = b.tolerance();
    for f in crate::topology::brep::p1::faces(b, None)? {
        if b.face(f)?.tolerance < body {
            set_tolerance(b, f, body, true, true)?;
        }
    }
    Ok(())
}

/// `delete pFace`: `~SmFace` notifies `SM_NO_DESTRUCTION` (`Notify(op, this, NULL,
/// NULL)` through the face's context, `GetContext()`: the environment's, else `k`'s;
/// no trim cache), whose status it ignores ([`SolidError::Unported`] propagates); the
/// surface it owns is dropped with its record; `~SmAObject` (`ClearAttributes`)
/// removes it from every attribute it uses.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id; the notification's
/// [`SolidError::Unported`]; those of `ClearAttributes`.
pub fn destroy(k: &mut Kernel, b: &mut Brep, f: FaceId, env: &mut NotifyEnv<'_>) -> Result<()> {
    b.face(f)?;
    let this = (env.key_of)(EntityRef::Face(f));
    edge::with_object_context(k, env, |n| {
        ignore_status(notify(
            b,
            f,
            n,
            None,
            NotifyOperation::Destruction,
            [Some(this), None, None],
        ))
    })?;
    b.remove_face_record(f)?;
    env.attributes.clear_attributes(this.key)
}

/// `Notify`: `PreEdit` resets the rectangular-trim flag to `UNSURE` and marks the
/// surface's trimmed surface cache (`trim_cache`, else the one the surface keeps) as modified; `PostEdit`,
/// `SplitInBrep`, `ChangeGeometry` and `Split` are passed to every edge use and vertex
/// use of the upward face use (clearing their cached UV trim curves and gaps); then the
/// notification goes to `SmTopology::Notify`.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id; [`SolidError::Unported`] for the edit
/// notifications (`GetUpwardEdgeuses`, `topology.face_p4`); those of the edge use,
/// vertex use and topology notifications.
pub fn notify(
    b: &mut Brep,
    f: FaceId,
    env: &mut NotifyEnv<'_>,
    trim_cache: Option<&mut TrimSrfCache<EntityRef>>,
    operation: NotifyOperation,
    data: [Option<ObjectRef>; 3],
) -> Result<()> {
    notify_loops(b, f, env, trim_cache, operation, data, None)
}

/// [`notify`] with the walk over edge uses and vertex uses limited to the uses of
/// `loops` that are on the face (`GetUpwardEdgeuses`/`GetUpwardVertexuses` with target
/// loops); `None` (or no loop) walks the whole face, as [`notify`].
///
/// Not upstream (#12063): for an edit that changes only some loops of a face, such as a
/// loop moved onto or off it, the uses of its other loops keep their vertices, curves
/// and surface, so their cached UV trims and gaps stay right and need no notice.
///
/// # Errors
///
/// Those of [`notify`].
pub fn notify_loops(
    b: &mut Brep,
    f: FaceId,
    env: &mut NotifyEnv<'_>,
    trim_cache: Option<&mut TrimSrfCache<EntityRef>>,
    operation: NotifyOperation,
    data: [Option<ObjectRef>; 3],
    loops: Option<&[LoopId]>,
) -> Result<()> {
    use NotifyOperation as N;
    let loops = loops.filter(|l| !l.is_empty());
    let [d1, d2, d3] = data;
    match operation {
        N::PreEdit => {
            // m_bRectangularTrim: UNSURE = Not yet set
            b.face_mut(f)?.rectangular_trim = face2::UNSURE;
            // the cache given, else the surface's own (GetObjectCache)
            if let Some(sc) = trim_cache {
                sc.base_mut().face_was_modified = true;
            } else if let Some(s) = b.face(f)?.surface.as_ref() {
                s.mark_trim_cache_face_modified();
            }
        }
        N::PostEdit | N::SplitInBrep | N::ChangeGeometry | N::Split => {
            // pass the notify call along to all Vertexuses, Edgeuses, and
            // Edgeuse->Vertexuses so that those can clean up their cached gaps
            //
            // (not upstream, #14329) An edge use's `PostEdit` changes nothing of it and
            // no record or attribute (`SmTopology` and `SmAObject` act on other
            // operations only), so with no notify callback in the context to see it,
            // the walk over the face's edge uses is skipped. It ran once per edge added
            // to a face, over every edge use of that face: building the cap of an
            // outline of N lines cost O(N²).
            let listened = env
                .context
                .as_deref()
                .is_some_and(crate::geom::context::Context::has_notify_observers);
            if operation == N::PostEdit && !listened {
                // (not upstream, #14329) An edge use's `PostEdit` changes nothing of it,
                // and `topo::notify` -> `a_object::notify` -> `object::notify` is a pure
                // no-op on `PostEdit` with no notify callback. Walk only the selected
                // loopuses inline (zero Vec allocation when no cached gaps are initialized)
                // and reset only vertex uses whose gaps are initialized (or dangling, so
                // error ordering matches `vu1::notify`).
                let mut reset_vus: Vec<VertexuseId> = Vec::new();
                {
                    let Some(fu) = b.face(f)?.faceuse else {
                        return Ok(());
                    };
                    let max_steps = b.edgeuses().len();
                    let visit_lu =
                        |lu: LoopuseId, reset_vus: &mut Vec<VertexuseId>| -> Result<()> {
                            use crate::topology::LoopuseStart;
                            match b.loopuse(lu)?.start {
                                LoopuseStart::Vertexuse(Some(vu)) => {
                                    #[cfg(test)]
                                    tests::VERTEX_USE_NOTICES.with(|n| n.set(n.get() + 1));
                                    match b.vertexuse(vu) {
                                        Ok(r)
                                            if !r.vertex_edge_gap.is_init()
                                                && !r.vertex_face_gap.is_init() => {}
                                        _ => reset_vus.push(vu),
                                    }
                                }
                                LoopuseStart::Vertexuse(None) => {
                                    return Err(SolidError::invalid_input(
                                        "topology::face::p4",
                                        "GetUpwardVertexuses: edge use without vertex use",
                                    ));
                                }
                                LoopuseStart::Unknown | LoopuseStart::Edgeuse(None) => {}
                                LoopuseStart::Edgeuse(Some(start)) => {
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
                                            return Err(SolidError::invalid_input(
                                                "topology::face::p4",
                                                "GetUpwardVertexuses: edge use without vertex use",
                                            ));
                                        };
                                        #[cfg(test)]
                                        tests::VERTEX_USE_NOTICES.with(|n| n.set(n.get() + 1));
                                        match b.vertexuse(vu) {
                                            Ok(r)
                                                if !r.vertex_edge_gap.is_init()
                                                    && !r.vertex_face_gap.is_init() => {}
                                            _ => reset_vus.push(vu),
                                        }
                                        eu = rec.ccw;
                                        if eu == Some(start) {
                                            break;
                                        }
                                    }
                                }
                            }
                            Ok(())
                        };
                    let faceuse = b.faceuse(fu)?;
                    if let Some(target_loops) = loops {
                        for &l in target_loops {
                            let lu = b.loop_(l)?.loopuse.ok_or_else(|| {
                                SolidError::invalid_input(
                                    "topology::edgeuse::p1",
                                    "GetLoopuses: loop without loop use",
                                )
                            })?;
                            if b.loopuse(lu)?.faceuse == Some(fu) {
                                visit_lu(lu, &mut reset_vus)?;
                                continue;
                            }
                            let other = b.loopuse(lu)?.mate.ok_or_else(|| {
                                SolidError::invalid_input(
                                    "topology::edgeuse::p1",
                                    "GetLoopuses: loop use without other loop use",
                                )
                            })?;
                            if b.loopuse(other)?.faceuse == Some(fu) {
                                visit_lu(other, &mut reset_vus)?;
                            }
                        }
                    } else {
                        for &lu in &faceuse.loopuses {
                            visit_lu(lu, &mut reset_vus)?;
                        }
                    }
                }
                for vu in reset_vus {
                    let r = b.vertexuse_mut(vu)?;
                    r.vertex_edge_gap.reset();
                    r.vertex_face_gap.reset();
                }
                return Ok(());
            }
            let eus = {
                #[cfg(test)]
                tests::EDGE_USE_WALKS.with(|n| n.set(n.get() + 1));
                upward_edgeuses(b, f, loops)?
            };
            let vus = upward_vertexuses(b, f, loops)?;
            #[cfg(test)]
            tests::VERTEX_USE_NOTICES.with(|n| n.set(n.get() + vus.len() as u64));
            for eu in eus {
                let this = (env.key_of)(EntityRef::Edgeuse(eu));
                eu2::notify(
                    b,
                    eu,
                    &mut *env.records,
                    &mut *env.attributes,
                    env.context.as_deref_mut(),
                    operation,
                    this,
                    data,
                )?;
            }
            for vu in vus {
                let this = (env.key_of)(EntityRef::Vertexuse(vu));
                vu1::notify(
                    b,
                    vu,
                    &mut *env.records,
                    &mut *env.attributes,
                    env.context.as_deref_mut(),
                    operation,
                    this,
                    data,
                )?;
            }
        }
        // SM_NO_UNKNOWN: SE_MSG only (compiled out of the release build)
        _ => {}
    }

    // Propagate notification up hierarchy
    let this = (env.key_of)(EntityRef::Face(f));
    topo::notify(
        &mut *env.records,
        &mut *env.attributes,
        env.context.as_deref_mut(),
        operation,
        this,
        d1,
        d2,
        d3,
    )
}

// ---- composites ---------------------------------------------------------------------------

/// `CreateComposites`: one closed composite curve per loop of the face use with
/// orientation `SM_OT_SAME`, made of copies of the loop's 3D edge curves with their
/// senses (`false` for an edge use running opposite to its loop). The B-rep is mutable:
/// `CreateCurvesFromFace` may create missing UV trim curves.
///
/// # Errors
///
/// Those of [`face2::create_curves_from_face`] (including [`SolidError::Unported`] for
/// edge loops); [`SolidError::InvalidInput`] when the loop counts exceed the curves or
/// orientations returned (upstream reads past them).
pub fn create_composites(k: &Kernel, b: &mut Brep, f: FaceId) -> Result<Vec<CompositeCurve>> {
    Ok(create_composites_with_edges(k, b, f)?
        .into_iter()
        .map(|(composite, _)| composite)
        .collect())
}

/// [`create_composites`], each composite with the edge of each of its segments, in
/// segment order (not upstream: the skin's face sources, tangency-labs/solidcore#3139).
///
/// # Errors
///
/// Those of [`create_composites`].
pub fn create_composites_with_edges(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
) -> Result<Vec<(CompositeCurve, Vec<EdgeId>)>> {
    // init output
    let mut composites = Vec::new();

    // Create List of Curves from Face Loops
    let fc = face2::create_curves_from_face(k, b, f, OrientType::Same, true, false)?;
    let mut curves = fc.curves_3d.unwrap_or_default().into_iter();
    let mut edges = fc.edges.into_iter();

    // for every loop
    let mut count = 0usize;
    for &num_crv in &fc.curve_loops {
        let mut senses = Vec::new();
        let mut loop_curves = Vec::new();
        let mut loop_edges = Vec::new();

        // for every edge in the loop
        for _ in 0..num_crv {
            let curve = curves
                .next()
                .ok_or_else(|| null("CreateComposites: fewer curves than loop edges"))?;
            let orient = fc
                .curve_orients
                .get(count)
                .copied()
                .ok_or_else(|| null("CreateComposites: fewer orientations than curves"))?;
            count += 1;

            // build Curve and Senses array
            loop_curves.push(curve);
            senses.push(orient != OrientType::Opposite);
            // (the edges add no failure: a caller checks there is one per segment)
            loop_edges.extend(edges.next());
        }

        // build CompositeCurve
        composites.push((
            CompositeCurve::with_curves(3, loop_curves, true, Some(&senses), None)?,
            loop_edges,
        ));
    }

    // all done
    Ok(composites)
}

// ---- loop orientation ---------------------------------------------------------------------

/// `sm_lLoopOrientationSampleLimit`: the sample budget of the 3D walk of
/// [`compute_loop_orientation`], shared by all its angular passes.
const LOOP_ORIENTATION_SAMPLE_LIMIT: usize = 65536;

/// `smos_Min(a, b)`: `a < b ? a : b`.
fn smos_min(a: f64, b: f64) -> f64 {
    if a < b {
        a
    } else {
        b
    }
}

/// `SmLoopOrientationSample`: the raw drop stays in the surface domain; the shifted UV
/// follows the loop continuously across periodic boundaries.
#[derive(Debug, Clone, Copy)]
struct LoopOrientationSample {
    param: f64,
    raw_uv: Point2,
    uv: Point2,
    shift: Vec2,
}

impl Default for LoopOrientationSample {
    fn default() -> Self {
        // `SmPoint2d` / `SmVector2d` default-construct to `SM_UNDEF_DOUBLE`
        Self {
            param: 0.0,
            raw_uv: Point2::UNDEF,
            uv: Point2::UNDEF,
            shift: Vec2::UNDEF,
        }
    }
}

/// `SmLoopOrientationSampler`: state shared by the sampling and refinement helpers. The
/// sample budget spans all angular passes; area, error and bounds are reset for each pass.
struct LoopOrientationSampler<'a> {
    k: &'a Kernel,
    surface: &'a Surface,
    face_tol: f64,
    face_domain: Extent2d,
    surf_domain: Extent2d,
    width: f64,
    height: f64,
    closed_u: bool,
    closed_v: bool,
    samples: usize,
    angle: f64,
    area: f64,
    error: f64,
    base: Point2,
    bounds: Extent2d,
}

impl LoopOrientationSampler<'_> {
    /// `SignedArea`: the dimensionless signed area of the triangle base-start-end.
    fn signed_area(&self, start: &LoopOrientationSample, end: &LoopOrientationSample) -> f64 {
        ((start.uv.x - self.base.x) / self.width) * ((end.uv.y - self.base.y) / self.height)
            - ((start.uv.y - self.base.y) / self.height) * ((end.uv.x - self.base.x) / self.width)
    }

    /// `Sample`: drops `curve(param)` onto the surface (guessing from `previous`'s raw
    /// UV) and follows `previous`'s period shift. `Ok(None)` when the sample budget is
    /// spent or the drop fails (upstream `FALSE` with a successful status).
    fn sample(
        &mut self,
        curve: &Curve,
        param: f64,
        previous: Option<&LoopOrientationSample>,
    ) -> Result<Option<LoopOrientationSample>> {
        self.samples += 1;
        if self.samples > LOOP_ORIENTATION_SAMPLE_LIMIT {
            return Ok(None);
        }
        let point = curve.evaluate_point(self.k, param)?;
        let drop = self.surface.drop_point::<NoObject>(
            self.k,
            point,
            &self.face_domain,
            &DropPointOptions {
                guess_uv: previous.map(|p| p.raw_uv),
                ..DropPointOptions::default()
            },
        )?;
        if !drop.success {
            return Ok(None);
        }
        let mut sample = LoopOrientationSample {
            param,
            raw_uv: drop.result_uv,
            uv: Point2::UNDEF,
            shift: Vec2::new(0.0, 0.0),
        };
        if let Some(previous) = previous {
            let mut prev_raw = previous.raw_uv;
            sample.shift = previous.shift;
            face2::check_seam_crossing(
                &mut prev_raw,
                sample.raw_uv,
                &self.surf_domain,
                self.closed_u,
                self.closed_v,
                &mut sample.shift,
            );
        }
        sample.uv = sample.raw_uv + sample.shift;
        self.bounds.add_point(sample.uv);
        Ok(Some(sample))
    }

    /// `Refine`: includes quarter points (a midpoint alone can miss an S-shaped
    /// excursion) and subdivides until each piece is flat, then sums the piece's area and
    /// error. `Ok(false)` when a sample fails or past depth 20 (upstream `FALSE` with a
    /// successful status).
    fn refine(
        &mut self,
        curve: &Curve,
        start: &LoopOrientationSample,
        end: &LoopOrientationSample,
        depth: u32,
    ) -> Result<bool> {
        let Some(quarter) = self.sample(
            curve,
            start.param + (end.param - start.param) * 0.25,
            Some(start),
        )?
        else {
            return Ok(false);
        };
        let Some(mid) = self.sample(
            curve,
            start.param + (end.param - start.param) * 0.5,
            Some(&quarter),
        )?
        else {
            return Ok(false);
        };
        let Some(three_quarter) = self.sample(
            curve,
            start.param + (end.param - start.param) * 0.75,
            Some(&mid),
        )?
        else {
            return Ok(false);
        };
        let chord = Vec2::new(
            (end.uv.x - start.uv.x) / self.width,
            (end.uv.y - start.uv.y) / self.height,
        );
        let length_sq = chord.length_squared();
        let mut deviation = 0.0;
        for test in [&quarter, &mid, &three_quarter] {
            let offset = Vec2::new(
                (test.uv.x - start.uv.x) / self.width,
                (test.uv.y - start.uv.y) / self.height,
            );
            let fraction = if length_sq > 0.0 {
                smos_max(
                    0.0,
                    smos_min(1.0, (chord.x * offset.x + chord.y * offset.y) / length_sq),
                )
            } else {
                0.0
            };
            let distance = (offset - chord * fraction).length();
            deviation = smos_max(deviation, distance);
        }
        let uv_tol = map_to_2d(self.k, self.face_tol, start.raw_uv, self.surface)?;
        let flatness = smos_max(
            uv_tol / smos_min(self.width, self.height),
            sm_sqrt(length_sq) * self.angle / 360.0,
        );
        if deviation > flatness {
            if depth >= 20 {
                return Ok(false);
            }
            return Ok(self.refine(curve, start, &quarter, depth + 1)?
                && self.refine(curve, &quarter, &mid, depth + 1)?
                && self.refine(curve, &mid, &three_quarter, depth + 1)?
                && self.refine(curve, &three_quarter, end, depth + 1)?);
        }
        // Sum local magnitudes so opposite bends cannot cancel the estimate.
        self.error += (self.signed_area(start, &quarter) + self.signed_area(&quarter, &mid)
            - self.signed_area(start, &mid))
        .abs()
            + (self.signed_area(start, &mid) + self.signed_area(&mid, end)
                - self.signed_area(start, end))
            .abs()
            + (self.signed_area(&mid, &three_quarter) + self.signed_area(&three_quarter, end)
                - self.signed_area(&mid, end))
            .abs();
        self.area += self.signed_area(start, &quarter)
            + self.signed_area(&quarter, &mid)
            + self.signed_area(&mid, &three_quarter)
            + self.signed_area(&three_quarter, end);
        Ok(true)
    }
}

/// The orientation of the closed UV loop of `uv_curves` (curve `i` taken backwards where
/// Not upstream: certified Green's-theorem signed area orientation for a closed UV loop
/// whose trims are clamped degree-1 non-rational B-spline polylines (`w == NOW` or `1.0`)
/// and/or clamped degree-2 positive-weight piecewise rational Bezier B-splines (interior
/// knots strictly increasing with multiplicity 2, e.g. NURBS circles, arcs, ellipses).
///
/// For any rational quadratic Bezier span `(P_0, P_1, P_2)` with positive weights
/// `w_0, w_1, w_2 > 0`, the signed lobe area between chord `P_0 -> P_2` and the arc is
/// `A_lobe = T * I(w_0, w_1, w_2)` where `T = 0.5 * ((P_1 - P_0) x (P_2 - P_0))` and
/// `I = int_0^inf 2 w_1 w_2 s^2 / D(s)^2 ds`. Since `h(s) = w_2 s^2 / D(s)` has
/// `h'(s) = (2 w_0 w_2 s + 2 w_1 w_2 s^2) / D(s)^2 > integrand > 0` on `(0, inf)` with
/// `h(0) = 0, h(inf) = 1`, we have strictly `0 < I < 1`, so `A_lobe` lies strictly inside
/// `[min(0, T), max(0, T)]`. Computed in outward-rounded interval arithmetic (`Ivl`)
/// without cloning `NurbsCurve`s or running polynomial quadrature; returns `None` when any
/// curve falls outside this form or the enclosure contains 0 (caller falls back to
/// `loop_area_sign`).
fn certified_low_degree_orientation(uv_curves: &[&Curve], senses: &[bool]) -> Option<OrientType> {
    use crate::blend::fillet_section::interval::Ivl;
    use crate::nurbs::math::{CPoint, NOW};

    if uv_curves.is_empty() || senses.len() < uv_curves.len() {
        return None;
    }
    for &c in uv_curves {
        let bs = c.b_spline_base()?;
        let nurb = bs.nurb.as_ref()?;
        let cpts = nurb.cpts();
        let knots = nurb.knots();
        let is_rat = nurb.is_rational();
        match nurb.degree() {
            1 => {
                if cpts.len() < 2 || knots.len() != cpts.len().checked_add(2)? {
                    return None;
                }
                let km2 = knots.len().checked_sub(2).and_then(|i| knots.get(i))?;
                let interior = knots.get(1..knots.len().saturating_sub(1))?;
                let (Some(&k0), Some(&k1), Some(&km1)) =
                    (knots.first(), knots.get(1), knots.last())
                else {
                    return None;
                };
                if !(k0 == k1
                    && *km2 == km1
                    && k0 < km1
                    && k0.is_finite()
                    && km1.is_finite()
                    && interior
                        .windows(2)
                        .all(|w| matches!(w, [a, b] if a.is_finite() && b.is_finite() && a < b)))
                {
                    return None;
                }
                if !cpts.iter().all(|cp| {
                    (cp.w != NOW) == is_rat
                        && (cp.w == NOW || cp.w == 1.0)
                        && cp.x.is_finite()
                        && cp.y.is_finite()
                }) {
                    return None;
                }
            }
            2 => {
                let n = cpts.len();
                if n < 3 || (n - 1) % 2 != 0 || knots.len() != n.checked_add(3)? {
                    return None;
                }
                let spans = (n - 1) / 2;
                let m = knots.len().checked_sub(1)?;
                let (Some(&k0), Some(&k1), Some(&k2)) = (knots.first(), knots.get(1), knots.get(2))
                else {
                    return None;
                };
                let (Some(&km2), Some(&km1), Some(&km0)) = (
                    knots.get(m.checked_sub(2)?),
                    knots.get(m.checked_sub(1)?),
                    knots.get(m),
                ) else {
                    return None;
                };
                if !(k0.is_finite()
                    && km0.is_finite()
                    && k0 == k1
                    && k1 == k2
                    && km2 == km1
                    && km1 == km0
                    && k0 < km0)
                {
                    return None;
                }
                for s in 0..spans {
                    let i_start = 2usize.checked_add(s.checked_mul(2)?)?;
                    let (&ks, &ke) = (knots.get(i_start)?, knots.get(i_start.checked_add(1)?)?);
                    if !(ks.is_finite() && ke.is_finite() && ks < ke) {
                        return None;
                    }
                    if s > 0 {
                        let &kp = knots.get(i_start.checked_sub(1)?)?;
                        if kp != ks {
                            return None;
                        }
                    }
                }
                if !cpts.iter().all(|cp| {
                    (cp.w != NOW) == is_rat
                        && (cp.w == NOW || (cp.w.is_finite() && cp.w > 0.0))
                        && cp.x.is_finite()
                        && cp.y.is_finite()
                }) {
                    return None;
                }
            }
            _ => return None,
        }
    }

    let euclid_ivl = |cp: &CPoint| -> Option<(Ivl, Ivl)> {
        if cp.w == NOW || cp.w == 1.0 {
            Some((Ivl::from(cp.x), Ivl::from(cp.y)))
        } else if cp.w.is_finite() && cp.w > 0.0 {
            let w = Ivl::from(cp.w);
            let x = Ivl::from(cp.x) / w;
            let y = Ivl::from(cp.y) / w;
            (x.lo.is_finite() && x.hi.is_finite() && y.lo.is_finite() && y.hi.is_finite())
                .then_some((x, y))
        } else {
            None
        }
    };

    let half = Ivl::from(0.5);
    let add_seg = |sum: Ivl, x0: Ivl, a: (Ivl, Ivl), b: (Ivl, Ivl)| -> Ivl {
        sum + ((a.0 - x0) + (b.0 - x0)) * (b.1 - a.1) * half
    };

    let mut first_pt: Option<(Ivl, Ivl)> = None;
    let mut prev_pt: Option<(Ivl, Ivl)> = None;
    let mut x0 = Ivl::from(0.0);
    let mut sum = Ivl::from(0.0);

    for (&c, &forwards) in uv_curves.iter().zip(senses.iter()) {
        let nurb = c.b_spline_base()?.nurb.as_ref()?;
        let cpts = nurb.cpts();
        match nurb.degree() {
            1 => {
                if forwards {
                    for cp in cpts {
                        let pt = euclid_ivl(cp)?;
                        if let Some(prev) = prev_pt {
                            sum = add_seg(sum, x0, prev, pt);
                        } else {
                            first_pt = Some(pt);
                            x0 = Ivl::from(pt.0.lo);
                        }
                        prev_pt = Some(pt);
                    }
                } else {
                    for cp in cpts.iter().rev() {
                        let pt = euclid_ivl(cp)?;
                        if let Some(prev) = prev_pt {
                            sum = add_seg(sum, x0, prev, pt);
                        } else {
                            first_pt = Some(pt);
                            x0 = Ivl::from(pt.0.lo);
                        }
                        prev_pt = Some(pt);
                    }
                }
            }
            2 => {
                let spans = (cpts.len() - 1) / 2;
                let mut emit_span =
                    |p0: (Ivl, Ivl), p1: (Ivl, Ivl), p2: (Ivl, Ivl)| -> Option<()> {
                        if let Some(prev) = prev_pt {
                            sum = add_seg(sum, x0, prev, p0);
                        } else {
                            first_pt = Some(p0);
                            x0 = Ivl::from(p0.0.lo);
                        }
                        sum = add_seg(sum, x0, p0, p2);
                        let tri =
                            ((p1.0 - p0.0) * (p2.1 - p0.1) - (p1.1 - p0.1) * (p2.0 - p0.0)) * half;
                        if !(tri.lo.is_finite() && tri.hi.is_finite()) {
                            return None;
                        }
                        sum = sum + Ivl::new(tri.lo.min(0.0), tri.hi.max(0.0));
                        prev_pt = Some(p2);
                        Some(())
                    };
                if forwards {
                    for s in 0..spans {
                        let base = s.checked_mul(2)?;
                        let p0 = euclid_ivl(cpts.get(base)?)?;
                        let p1 = euclid_ivl(cpts.get(base.checked_add(1)?)?)?;
                        let p2 = euclid_ivl(cpts.get(base.checked_add(2)?)?)?;
                        emit_span(p0, p1, p2)?;
                    }
                } else {
                    for s in (0..spans).rev() {
                        let base = s.checked_mul(2)?;
                        let p0 = euclid_ivl(cpts.get(base.checked_add(2)?)?)?;
                        let p1 = euclid_ivl(cpts.get(base.checked_add(1)?)?)?;
                        let p2 = euclid_ivl(cpts.get(base)?)?;
                        emit_span(p0, p1, p2)?;
                    }
                }
            }
            _ => return None,
        }
    }
    if let (Some(prev), Some(first)) = (prev_pt, first_pt) {
        sum = add_seg(sum, x0, prev, first);
    }
    if !(sum.lo.is_finite() && sum.hi.is_finite()) {
        return None;
    }
    if sum.lo > 0.0 {
        Some(OrientType::Same)
    } else if sum.hi < 0.0 {
        Some(OrientType::Opposite)
    } else {
        None
    }
}

/// Borrowed variant of [`uv_loop_orientation`] (no `bounds`, avoids cloning every trim
/// curve when all trims are already present on `b`).
fn uv_loop_orientation_refs(
    k: &Kernel,
    uv_curves: &[&Curve],
    senses: &[bool],
) -> Result<OrientType> {
    if let Some(orient) = certified_low_degree_orientation(uv_curves, senses) {
        return Ok(orient);
    }
    let mut nurbs = Vec::new();
    for &c in uv_curves {
        let Some(bs) = c.b_spline_base() else {
            return Ok(OrientType::Unknown);
        };
        nurbs.push(NurbsCurve::of(bs)?);
    }
    if senses.len() < nurbs.len() {
        return Err(null("ComputeLoopOrientation: fewer senses than curves"));
    }
    let lp: Vec<(&NurbsCurve, bool)> = nurbs.iter().zip(senses.iter().copied()).collect();
    // the control polygons first: a sign they decide is the area's, so the one certified
    if let Some(positive) = crate::mass::loop_area::bezier_hull_area_sign(&lp) {
        return Ok(if positive {
            OrientType::Same
        } else {
            OrientType::Opposite
        });
    }
    Ok(match loop_area_sign(k, &lp)? {
        LoopAreaSign::Positive(_) => OrientType::Same,
        LoopAreaSign::Negative(_) => OrientType::Opposite,
        LoopAreaSign::Undecided(_) => OrientType::Unknown,
    })
}

/// Whether `eu` has a UV trim that is a `Line` or clamped non-rational degree-1 `BSpline`
/// covering its edge's finite interval (so `normalized_evaluate` at its ends is infallible).
fn has_infallible_linear_trim(b: &Brep, eu: EdgeuseId) -> Result<bool> {
    let Some(trim) = eu1::uv_trim_curve(b, eu)?.0 else {
        return Ok(false);
    };
    let Some(e) = eu1::edge(b, eu)? else {
        return Ok(false);
    };
    let edge_ivl = b.edge(e)?.interval;
    if !(edge_ivl.min().is_finite()
        && edge_ivl.max().is_finite()
        && edge_ivl.min() <= edge_ivl.max())
    {
        return Ok(false);
    }
    let nat = trim.natural_interval();
    if !(nat.min().is_finite()
        && nat.max().is_finite()
        && edge_ivl.min() >= nat.min() - EFF_ZERO
        && edge_ivl.max() <= nat.max() + EFF_ZERO)
    {
        return Ok(false);
    }
    match trim.kind() {
        CurveKind::Line(_) => Ok(true),
        CurveKind::BSpline(bs) => {
            let Some(nurb) = bs.nurb.as_ref() else {
                return Ok(false);
            };
            let cpts = nurb.cpts();
            let knots = nurb.knots();
            let valid = nurb.degree() == 1
                && cpts.len() >= 2
                && knots.len() == cpts.len() + 2
                && knots.first() == knots.get(1)
                && knots.len().checked_sub(2).and_then(|i| knots.get(i)) == knots.last()
                && knots
                    .windows(2)
                    .all(|w| matches!(w, [a, b] if a.is_finite() && b.is_finite() && a <= b))
                && cpts.iter().all(|cp| {
                    (cp.w == crate::nurbs::math::NOW || cp.w == 1.0)
                        && cp.x.is_finite()
                        && cp.y.is_finite()
                });
            Ok(valid)
        }
        _ => Ok(false),
    }
}

/// Not upstream (under `Kernel::memoize_curve_caches`): proves `face2::are_connected(prev, eu)`
/// returns `true` on a planar face without calling `compute_uv_point` (`local_point_solve`)
/// twice when `mate(prev)` and `eu` meet at the same vertex `v`, `v`'s orthogonal planar
/// projection lies inside the face domain well within `v.tolerance + face.tolerance`, and
/// all four corner trims are infallible linear trims (so both `compute_uv_point` calls
/// converge to the identical planar projection). Returns `Ok(None)` to fall back to
/// `face2::are_connected`.
fn planar_corner_connected(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    prev: EdgeuseId,
    eu: EdgeuseId,
) -> Result<Option<bool>> {
    use crate::surface::surface::SurfaceKind;
    use crate::topology::VertexuseOwner;

    if !k.memoize_curve_caches {
        return Ok(None);
    }
    let Some(surface) = b.face(f)?.surface.as_ref() else {
        return Ok(None);
    };
    let SurfaceKind::Plane(plane) = surface.kind() else {
        return Ok(None);
    };
    let Some(mate) = eu1::mate(b, prev)? else {
        return Ok(None);
    };
    let (Some(vu1), Some(vu2)) = (eu1::vertexuse(b, mate)?, eu1::vertexuse(b, eu)?) else {
        return Ok(None);
    };
    let (Some(v1), Some(v2)) = (vu1::vertex(b, vu1)?, vu1::vertex(b, vu2)?) else {
        return Ok(None);
    };
    if v1 != v2 {
        return Ok(None);
    }
    let (VertexuseOwner::Edgeuse(Some(eu_a)), VertexuseOwner::Edgeuse(Some(eu_b))) =
        (b.vertexuse(vu1)?.owner, b.vertexuse(vu2)?.owner)
    else {
        return Ok(None);
    };
    if eu1::face(b, eu_a)? != Some(f) || eu1::face(b, eu_b)? != Some(f) {
        return Ok(None);
    }
    let (Some(cw_a), Some(cw_b)) = (b.edgeuse(eu_a)?.cw, b.edgeuse(eu_b)?.cw) else {
        return Ok(None);
    };
    if !(has_infallible_linear_trim(b, eu_a)?
        && has_infallible_linear_trim(b, cw_a)?
        && has_infallible_linear_trim(b, eu_b)?
        && has_infallible_linear_trim(b, cw_b)?)
    {
        return Ok(None);
    }
    let domain = face2::uv_domain(b, f)?;
    if !(domain.min().x.is_finite()
        && domain.min().y.is_finite()
        && domain.max().x.is_finite()
        && domain.max().y.is_finite()
        && domain.min().x <= domain.max().x
        && domain.min().y <= domain.max().y)
    {
        return Ok(None);
    }
    let vert = b.vertex(v1)?;
    let (v_pt, v_tol) = (vert.point, vert.tolerance);
    let f_tol = b.face(f)?.tolerance;
    if !(v_pt.x.is_finite()
        && v_pt.y.is_finite()
        && v_pt.z.is_finite()
        && v_tol.is_finite()
        && v_tol > 0.0
        && f_tol.is_finite()
        && f_tol >= 0.0)
    {
        return Ok(None);
    }
    let uv_raw = plane.project_point_to_uv_domain(v_pt);
    if !(uv_raw.x.is_finite() && uv_raw.y.is_finite() && domain.contains_point(uv_raw, 0.0)) {
        return Ok(None);
    }
    let surf_pt = plane.evaluate_point_fast(uv_raw);
    if !(surf_pt.x.is_finite() && surf_pt.y.is_finite() && surf_pt.z.is_finite()) {
        return Ok(None);
    }
    if v_pt.distance(surf_pt) > (v_tol + f_tol) * 0.5 {
        return Ok(None);
    }
    let uv_tol = map_to_2d(k, v_tol, uv_raw, surface)?;
    if !(uv_tol.is_finite() && uv_tol > 1e-10) {
        return Ok(None);
    }
    Ok(Some(true))
}

/// The orientation of the closed UV loop of `uv_curves` (curve `i` taken backwards where
/// `senses[i]` is false) from the sign of its certified signed area
/// ([`loop_area_sign`]; first from the control polygons of the curves' Bézier pieces where
/// they decide it, [`crate::mass::loop_area::bezier_hull_area_sign`], the same sign without
/// a Taylor model per span): `Same` above 0, `Opposite` below, `Unknown` where the enclosure
/// holds 0 or a curve has no NURBS form. With `bounds`, it receives the samples of
/// upstream's `ComputeProjectedLoopOrientation` walk, as before (the box only; its
/// orientation is not used).
pub fn uv_loop_orientation(
    k: &Kernel,
    uv_curves: &[Curve],
    senses: &[bool],
    bounds: Option<&mut Extent2d>,
) -> Result<OrientType> {
    if let Some(b) = bounds {
        let normal = Vec3::new(0.0, 0.0, 1.0);
        match CompositeCurve::compute_projected_loop_orientation(
            k,
            uv_curves,
            senses,
            normal,
            Some(b),
        ) {
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            _ => {}
        }
    }
    let refs: Vec<&Curve> = uv_curves.iter().collect();
    uv_loop_orientation_refs(k, &refs, senses)
}

/// `ComputeLoopOrientation`: the orientation of loop `l` on the face: `Same` (counter-
/// clockwise in UV), `Opposite` (clockwise) or `Unknown`. A vertex loop is `Opposite`
/// without measuring an area. Without `do_3d_loop_computation`, the edge uses' existing
/// or generated UV trim curves decide when they form a connected loop, by the sign of the
/// loop's certified signed area (not upstream: upstream compares a sampled polygon's area
/// with its box's, which takes a thin loop far from the origin for zero area; #15107);
/// an undecided sign goes on to the 3D walk. Otherwise (or
/// when they do not decide) the defining 3D curves are sampled in passes of decreasing
/// angle tolerance (10, 1, 0.1 degrees), keeping every knot and tessellating each span
/// separately; the samples are dropped onto a copy of the surface and their signed UV
/// area is refined adaptively. Unresolved area, a failed drop, an exhausted sample budget
/// or a walk ending on another periodic copy of its start is `Unknown`. With
/// `uv_bounds`, it is reset and receives the UV bounds of the deciding walk.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id; [`SolidError::InvalidInput`] for missing
/// topology, a face without surface, an edge without curve, an edge loop without edge
/// uses on the UV path (upstream reads an empty array, UB-189); those of the surface
/// copy, knots, tessellations, evaluations and drops; [`SolidError::Unported`] (from
/// `GetOrCreateUVTrimCurve`).
#[allow(clippy::too_many_lines)] // one upstream routine
pub fn compute_loop_orientation(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    l: LoopId,
    mut uv_bounds: Option<&mut Extent2d>,
    do_3d_loop_computation: bool,
) -> Result<OrientType> {
    // init output
    if let Some(bounds) = uv_bounds.as_deref_mut() {
        *bounds = Extent2d::new();
    }

    // get Loopuses
    let (lu1, _lu2) = lu1::loop_loopuses(b, l)?;

    // VertexLoops are InnerLoops
    if lu1::is_vertex_loopuse(b, lu1)? {
        return Ok(OrientType::Opposite);
    }

    // arrive here for EdgeLoop type Loops - Work from the Edgeuses of pLU1.
    let edgeuses = lu1::edgeuses(b, lu1, None, None)?;

    // Integrate UVArea within the loop by walking the UVTrimCurves to determine its
    // orientation. The normal path can use or create derived trims. An explicit 3D
    // request skips this path even when cached trims are present.
    let mut senses: Vec<bool> = Vec::new();
    let mut uv_curves_ok = !do_3d_loop_computation;

    // for every Loop->Edgeuse
    for (ii, &eu) in edgeuses.iter().enumerate() {
        if !uv_curves_ok {
            break;
        }
        let ok = if let Some(existing) = eu3::existing_uv_trim_curve(b, eu, false)? {
            existing.status.is_ok()
        } else {
            get_or_create_uv_trim_curve(k, b, eu, false)?.0.is_ok()
        };
        let has_uv_curve = ok && eu1::uv_trim_curve(b, eu)?.0.is_some();

        // no work - UVTrimCurve is missing - go try the 3d algorithm
        if !has_uv_curve {
            uv_curves_ok = false; // If a problem with any uv curve, force 3d computation.
            break;
        }

        // build UVTrimCurve sense array
        senses.push(eu1::orientation(b, eu)? == OrientType::Same);

        // Check if UVTrimCurves are connected in UV space (not always near
        // singularities). If not, then don't use uv curves - try 2d algorithm
        if ii > 0 {
            let prev = edgeuses
                .get(ii - 1)
                .copied()
                .ok_or_else(|| null("ComputeLoopOrientation: no previous edge use"))?;
            let connected = match planar_corner_connected(k, b, f, prev, eu)? {
                Some(c) => c,
                None => face2::are_connected(k, b, prev, eu, true, false)?.connected,
            };
            if !connected {
                uv_curves_ok = false;
                break;
            }
        }
    }

    // Check LastEdge-to-FirstEdge UVSpace end-to-end connectedness.
    if uv_curves_ok {
        let (Some(&last), Some(&first)) = (edgeuses.last(), edgeuses.first()) else {
            return Err(null("ComputeLoopOrientation: loop use without edge uses"));
        };
        let connected = match planar_corner_connected(k, b, f, last, first)? {
            Some(c) => c,
            None => face2::are_connected(k, b, last, first, true, false)?.connected,
        };
        if !connected {
            uv_curves_ok = false;
        }
    }

    // when all the UVTrimCurves are available, connected, and form a closed loop
    if uv_curves_ok {
        // Not upstream (#15107): the sign of the loop's certified signed area, not a
        // sampled polygon's area against its box (a thin loop far from the origin has an
        // area far below its box's and came out zero area).
        let uv_orient = if let Some(bounds) = uv_bounds.as_deref_mut() {
            let mut uv_curves: Vec<Curve> = Vec::new();
            for &eu in &edgeuses {
                if let Some(c) = eu1::uv_trim_curve(b, eu)?.0 {
                    uv_curves.push(c.clone());
                }
            }
            uv_loop_orientation(k, &uv_curves, &senses, Some(bounds))
        } else {
            let mut uv_refs: Vec<&Curve> = Vec::new();
            for &eu in &edgeuses {
                if let Some(c) = eu1::uv_trim_curve(b, eu)?.0 {
                    uv_refs.push(c);
                }
            }
            uv_loop_orientation_refs(k, &uv_refs, &senses)
        };
        match uv_orient {
            Ok(o) if o != OrientType::Unknown => return Ok(o),
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            // a failure or an undecided sign falls through to the 3D walk
            _ => {}
        }
    }

    // Work from defining geometry. In particular, TRUE must not trust cached trims.
    loop_orientation_3d(k, b, f, &edgeuses, uv_bounds)
}

/// [`compute_loop_orientation`] with `do_3d_loop_computation` (`TRUE`), which reads the
/// B-rep only: the UV trim curves are neither used nor made.
///
/// # Errors
///
/// As [`compute_loop_orientation`].
pub fn compute_loop_orientation_3d(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    l: LoopId,
    mut uv_bounds: Option<&mut Extent2d>,
) -> Result<OrientType> {
    // init output
    if let Some(bounds) = uv_bounds.as_deref_mut() {
        *bounds = Extent2d::new();
    }

    // get Loopuses
    let (lu1, _lu2) = lu1::loop_loopuses(b, l)?;

    // VertexLoops are InnerLoops
    if lu1::is_vertex_loopuse(b, lu1)? {
        return Ok(OrientType::Opposite);
    }
    let edgeuses = lu1::edgeuses(b, lu1, None, None)?;
    loop_orientation_3d(k, b, f, &edgeuses, uv_bounds)
}

/// Not upstream: the orientation of a loop on a planar face from the sign of its certified signed
/// area ([`projected_area_sign`]): its edge uses' 3D curves (each on its edge's range, in the
/// edge use's sense) seen along the axis the plane's natural normal is nearest, so that no
/// coordinate is rotated or rounded. A planar loop seen along an axis has its area times the
/// normal's component along it, so the sign there, times that component's, is the sign about
/// the normal, which the plane's linear UV map keeps. The side is taken only when the area
/// clears `2 tol L` (`tol` the B-rep's tolerance, `L` a bound on the length of the edges on
/// their ranges, [`pieces_length`]): edges within their tolerance of where they are, and out
/// of the plane by as much, can move the area by about that, so a thinner loop (a sliver
/// whose side is not defined at the tolerance) is the walk's to decide, as before. `None`
/// (the walk decides) for that, a face that is not a plane, a loop of lines only (a polygon,
/// which the walk takes at its corners, more cheaply), an edge with no B-spline form, or an
/// enclosure that does not decide within [`sign_cuts`] bisections, so that the sign costs
/// about what the walk does or less. A loop of a skin's section face (a few dozen lines and
/// arcs) took the walk a millisecond and more.
fn planar_loop_orientation(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    edgeuses: &[EdgeuseId],
) -> Result<Option<OrientType>> {
    let surface = surface_of(b, f)?;
    if !matches!(
        surface.kind(),
        crate::surface::surface::p2::SurfaceKind::Plane(_)
    ) || edgeuses.is_empty()
    {
        return Ok(None);
    }
    let domain = face2::uv_domain(b, f)?;
    let Ok(normal) = surface.evaluate_normal(k, domain.evaluate(0.5, 0.5), Side::Left, Side::Left)
    else {
        return Ok(None);
    };
    let n = [normal.x, normal.y, normal.z];
    let Some(plane) = CoordinatePlane::facing(n) else {
        return Ok(None);
    };
    let (_, along) = plane.split(n);
    // a polygon: the walk's
    let mut all_lines = true;
    for &eu in edgeuses {
        let Some(edge) = eu1::edge(b, eu)? else {
            return Ok(None);
        };
        if !matches!(edge_curve(b, edge)?.kind(), CurveKind::Line(_)) {
            all_lines = false;
            break;
        }
    }
    if all_lines {
        return Ok(None);
    }
    let mut curves = Vec::new();
    for &eu in edgeuses {
        let Some(edge) = eu1::edge(b, eu)? else {
            return Ok(None);
        };
        let spline = match edge_curve(b, edge)?.bspline_part(k) {
            Ok(Some(spline)) => spline,
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Ok(None) | Err(_) => return Ok(None),
        };
        let Ok(curve) = NurbsCurve::of(&spline) else {
            return Ok(None);
        };
        let interval = edge::interval(b, edge)?;
        let forwards = eu1::orientation(b, eu)? == OrientType::Same;
        curves.push((curve, forwards, [interval.min(), interval.max()]));
    }
    let pieces: Vec<LoopPiece<'_>> = curves
        .iter()
        .map(|(curve, forwards, range)| LoopPiece {
            curve,
            forwards: *forwards,
            range: *range,
        })
        .collect();
    let loops = [pieces];
    let Some(length) = pieces_length(&loops)? else {
        return Ok(None);
    };
    let floor = 2.0 * b.tolerance() * length;
    if !floor.is_finite() {
        return Ok(None);
    }
    Ok(
        projected_area_sign(k, &loops, plane, floor, sign_cuts)?.map(|positive| {
            if positive == (along > 0.0) {
                OrientType::Same
            } else {
                OrientType::Opposite
            }
        }),
    )
}

/// Not upstream: the key of the 3D walk of a face loop ([`loop_orientation_walk`]), the digest
/// of all it reads: face `f`'s surface, tolerance and parameter domain
/// ([`check_memo::surface_id`]); for each of `edgeuses` in order its sense and its edge's curve,
/// interval and tolerance ([`check_memo::edge_geometry_id`]); the B-rep's tolerance, which sets
/// the floor of the planar shortcut ([`planar_loop_orientation`]); all under the kernel's inputs
/// ([`check_memo::salt`]). The walk reads no vertex position and not the face's sense on its
/// surface. Its answer is a function of these alone (its sample budget and passes are
/// constants), so a loop met again with the same content walks to the same answer: a blend's
/// candidate results, refused and built again with other edges, carry the same corner patch,
/// each walked again at seconds a time. `None` when the memo is off, or a part has no digest (a
/// blend's own definition).
fn loop_walk_key(k: &Kernel, b: &Brep, f: FaceId, edgeuses: &[EdgeuseId]) -> Option<ContentId> {
    let mut d = Digest::new();
    d.tag(0x100F);
    d.hashed(&check_memo::salt(k, false)?);
    d.hashed(&check_memo::surface_id(b, f)?);
    d.f64(b.tolerance());
    d.usize(edgeuses.len());
    for &eu in edgeuses {
        d.hashed(&eu1::orientation(b, eu).ok()?);
        d.hashed(&check_memo::edge_geometry_id(b, eu1::edge(b, eu).ok()??)?);
    }
    Some(d.finish())
}

/// Upstream's `SmOrientType` code of `o`, as the check memo keeps it.
const fn orient_code(o: OrientType) -> u8 {
    match o {
        OrientType::Unknown => 0,
        OrientType::Same => 1,
        OrientType::Opposite => 2,
    }
}

/// The orientation of upstream's `SmOrientType` code `code` ([`orient_code`]).
const fn orient_of_code(code: u8) -> OrientType {
    match code {
        1 => OrientType::Same,
        2 => OrientType::Opposite,
        _ => OrientType::Unknown,
    }
}

/// The defining-geometry walk of [`compute_loop_orientation`] over the loop's edge uses
/// ([`loop_orientation_walk`]). Not upstream: without `uv_bounds` asked for, an answer the walk
/// gave before for the same content is taken ([`loop_walk_key`]); the walk reads nothing else
/// and changes nothing, so its answer is the same.
fn loop_orientation_3d(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    edgeuses: &[EdgeuseId],
    uv_bounds: Option<&mut Extent2d>,
) -> Result<OrientType> {
    let key = if uv_bounds.is_none() {
        loop_walk_key(k, b, f, edgeuses)
    } else {
        None
    };
    if let Some(found) = key.and_then(|key| check_memo::loop_walk(k, key)) {
        return Ok(orient_of_code(found));
    }
    if uv_bounds.is_none() && loop_is_a_slit(k, b, f, edgeuses)? {
        return Ok(OrientType::Unknown);
    }
    #[cfg(test)]
    tests::LOOP_WALKS.with(|n| n.set(n.get() + 1));
    let found = loop_orientation_walk(k, b, f, edgeuses, uv_bounds)?;
    if let Some(key) = key {
        check_memo::keep_loop_walk(k, key, orient_code(found));
    }
    Ok(found)
}

/// Not upstream (#42292): whether the loop runs along each of its curves once each way, on a
/// surface closed in neither direction: a slit without width. What it encloses cancels, so the walk
/// ([`loop_orientation_walk`]) can only end at `Unknown`, after all its passes, each finer than the
/// one before: seconds a face on a surface that is slow to drop onto, a blend's own definition.
/// The curves are the same where their content is, and their ranges to rounding. On a surface
/// closed in a direction (a whole torus's face, whose seams run each way) such a loop can enclose
/// the whole of it, and is walked, as is one with a curve that has no digest.
fn loop_is_a_slit(k: &Kernel, b: &Brep, f: FaceId, edgeuses: &[EdgeuseId]) -> Result<bool> {
    use crate::geom::content::Content;

    if edgeuses.is_empty() || edgeuses.len() % 2 != 0 {
        return Ok(false);
    }
    let mut runs = Vec::new();
    for &eu in edgeuses {
        let edge = eu1::edge(b, eu)?.ok_or_else(|| null("edge use without edge"))?;
        let mut d = Digest::new();
        if edge_curve(b, edge)?.content(&mut d).is_none() {
            return Ok(false);
        }
        let same = eu1::orientation(b, eu)? == OrientType::Same;
        runs.push((d.finish(), edge::interval(b, edge)?, same, false));
    }
    let near = |a: f64, b: f64| (a - b).abs() <= 1e-12 * (1.0 + a.abs());
    for i in 0..runs.len() {
        let Some(&(curve, range, same, paired)) = runs.get(i) else {
            return Ok(false);
        };
        if paired {
            continue;
        }
        let Some(back) = runs.iter_mut().skip(i + 1).find(|r| {
            !r.3 && r.0 == curve
                && r.2 != same
                && near(r.1.min(), range.min())
                && near(r.1.max(), range.max())
        }) else {
            return Ok(false);
        };
        back.3 = true;
    }
    let surface = surface_of(b, f)?;
    let domain = surface.natural_uv_domain_with_nurb(k)?;
    let closed_u = surface.is_closed(k, &domain, SurfParamType::U, None, false)?;
    let closed_v = surface.is_closed(k, &domain, SurfParamType::V, None, false)?;
    Ok(!closed_u.0 && !closed_v.0)
}

/// The defining-geometry walk itself (upstream's).
#[allow(clippy::too_many_lines)] // one upstream routine
fn loop_orientation_walk(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    edgeuses: &[EdgeuseId],
    mut uv_bounds: Option<&mut Extent2d>,
) -> Result<OrientType> {
    // (not upstream) a loop on a plane, its UV bounds not asked for: its signed area, when
    // that settles the side, without sampling and projecting it into UV
    if uv_bounds.is_none() {
        if let Some(orientation) = planar_loop_orientation(k, b, f, edgeuses)? {
            return Ok(orientation);
        }
    }
    let surf_copy = surface_of(b, f)?.copy(k)?;
    let face_domain = face2::uv_domain(b, f)?;
    let width = face_domain.x_length();
    let height = face_domain.y_length();
    if width <= 0.0 || height <= 0.0 || edgeuses.is_empty() {
        return Ok(OrientType::Unknown);
    }
    let surf_domain = surf_copy.natural_uv_domain_with_nurb(k)?;
    let closed_u = surf_copy
        .is_closed(k, &surf_domain, SurfParamType::U, None, false)?
        .0;
    let closed_v = surf_copy
        .is_closed(k, &surf_domain, SurfParamType::V, None, false)?
        .0;
    let mut sampler = LoopOrientationSampler {
        k,
        surface: &surf_copy,
        face_tol: face2::tolerance(b, f)?,
        face_domain,
        surf_domain,
        width,
        height,
        closed_u,
        closed_v,
        samples: 0,
        angle: 0.0,
        area: 0.0,
        error: 0.0,
        base: Point2::UNDEF,
        bounds: Extent2d::new(),
    };

    // Use dimensionless UV area, translated near the loop to avoid cancellation.
    // Error estimates below are refinement differences, not certified bounds.
    let area_floor = 1e-8;
    let mut angle = 10.0;
    while angle >= 0.1 {
        sampler.angle = angle;
        sampler.area = 0.0;
        sampler.error = 0.0;
        let mut first = LoopOrientationSample::default();
        let mut previous = LoopOrientationSample::default();
        let mut have_point = false;
        sampler.bounds.init();
        for &eu in edgeuses {
            let edge = eu1::edge(b, eu)?.ok_or_else(|| null("edge use without edge"))?;
            let curve = edge_curve(b, edge)?;
            let interval = edge::interval(b, edge)?;
            if interval.length() <= 0.0 {
                return Ok(OrientType::Unknown);
            }

            // Never step over an entire knot span, even when its parameter width is tiny.
            // Tessellate independently within each span and retain knots.
            let (knots, _) = curve.knots_with_status(k, Some(&interval))?.into_result()?;
            let mut breaks = vec![interval.min()];
            for &knot in &knots {
                if breaks.last().is_some_and(|&last| knot > last) && knot < interval.max() {
                    breaks.push(knot);
                }
            }
            breaks.push(interval.max());
            let mut params = vec![interval.min()];
            for span_ends in breaks.windows(2) {
                let &[span_min, span_max] = span_ends else {
                    continue;
                };
                let span = Extent1d::from_min_max(span_min, span_max);
                // no chord-height tolerance, the pass's angle tolerance, at least 3 segments
                let span_params = curve.tessellate(k, &span, 0.0, angle, 3)?.parameters;
                for &param in &span_params {
                    if params.last().is_some_and(|&last| param > last) && param < span.max() {
                        params.push(param);
                    }
                }
                params.push(span.max());
                if params.len() > LOOP_ORIENTATION_SAMPLE_LIMIT {
                    return Ok(OrientType::Unknown);
                }
            }

            let same = eu1::orientation(b, eu)? == OrientType::Same;
            let n = params.len();
            let param_at = |i: usize| -> Result<f64> {
                params
                    .get(if same { i } else { n - 1 - i })
                    .copied()
                    .ok_or_else(|| null("ComputeLoopOrientation: sample out of range"))
            };
            let Some(mut start) =
                sampler.sample(curve, param_at(0)?, have_point.then_some(&previous))?
            else {
                return Ok(OrientType::Unknown);
            };
            if have_point {
                sampler.area += sampler.signed_area(&previous, &start);
            } else {
                first = start;
                sampler.base = start.uv;
                have_point = true;
            }
            for i in 1..n {
                let Some(end) = sampler.sample(curve, param_at(i)?, Some(&start))? else {
                    return Ok(OrientType::Unknown);
                };
                if !sampler.refine(curve, &start, &end, 0)? {
                    return Ok(OrientType::Unknown);
                }
                start = end;
            }
            previous = start;
        }
        if let Some(bounds) = uv_bounds.as_deref_mut() {
            *bounds = sampler.bounds;
        }
        // A closed 3D loop can wind around a periodic direction without closing in
        // continuous UV. Do not assign an orientation from that open path. Compare
        // endpoints, not just the shift: a walk from the low boundary to the high
        // boundary can span a period without any raw seam jump.
        if (sampler.closed_u
            && (previous.uv.x - first.uv.x).abs() > 0.5 * sampler.surf_domain.x_length())
            || (sampler.closed_v
                && (previous.uv.y - first.uv.y).abs() > 0.5 * sampler.surf_domain.y_length())
        {
            return Ok(OrientType::Unknown);
        }
        sampler.area += sampler.signed_area(&previous, &first);
        // Not upstream (fork tangency-labs/smlib 54ca3e0, WR-561): the floor is relative to
        // the loop's own bounding box (dimensionless too), so a small hole in a large face
        // is oriented as a large one is; a box with no width or no height bounds no area.
        let box_u = sampler.bounds.x_length() / sampler.width;
        let box_v = sampler.bounds.y_length() / sampler.height;
        if !(box_u > EFF_ZERO && box_v > EFF_ZERO) {
            angle /= 10.0;
            continue;
        }
        let floor = area_floor * box_u * box_v;
        if sampler.area.abs() > 8.0 * sampler.error + floor {
            return Ok(if sampler.area > 0.0 {
                OrientType::Same
            } else {
                OrientType::Opposite
            });
        }
        angle /= 10.0;
    }
    // Unresolved area, failed projection, or exhausted refinement stays UNKNOWN.
    Ok(OrientType::Unknown)
}

// ---- UV trim curves -----------------------------------------------------------------------

/// The gap statistics of [`create_uv_trim_curves`].
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct UvTrimCurveGaps {
    /// `rdMeanCurveSurfaceGap`: average new UV trim curve/surface distance.
    pub mean_curve_surface_gap: f64,
    /// `rdMaxCurveSurfaceGap`: largest UV trim curve/surface distance.
    pub max_curve_surface_gap: f64,
    /// `rdMean3DVertexGap`: average vertex/edge use start distance.
    pub mean_3d_vertex_gap: f64,
    /// `rdMax3DVertexGap`: largest vertex/edge use start distance.
    pub max_3d_vertex_gap: f64,
    /// `rdMeanPSCurveCurveGap`: average UV gap between an edge use and its clockwise
    /// neighbour.
    pub mean_ps_curve_curve_gap: f64,
    /// `rdMaxPSCurveCurveGap`: largest such UV gap.
    pub max_ps_curve_curve_gap: f64,
}

/// `CreateUVTrimCurves`: gives every edge use of the face a UV trim curve (the best of
/// `opt_uv_curves` with their orientations when given, else a new drop), closes small
/// UV gaps between consecutive edge uses away from poles, and with
/// `adjust_tolerances` raises vertex tolerances to twice their 3D gap, padded by
/// [`crate::geom::tol::GAP_REMEASURE_ULPS`] (not upstream: exactly twice). Returns the gap
/// statistics.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id; [`SolidError::InvalidInput`] for missing
/// topology or surface; those of the curve searches, edits and evaluations;
/// [`SolidError::Unported`] (`GetUpwardLoopuses`, `GetBrep`; from `NormalizedEvaluate`
/// and `GetOrCreateUVTrimCurve`).
pub fn create_uv_trim_curves(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    adjust_tolerances: bool,
    opt_uv_curves: Option<(&mut [Option<Curve>], &[OrientType])>,
) -> Result<UvTrimCurveGaps> {
    create_uv_trim_curves_notified(k, b, f, adjust_tolerances, opt_uv_curves, None)
}

/// [`create_uv_trim_curves`] whose UV trim curve edits notify through `env`: the end
/// point moves of `sm_FixUVTrimCurves` ([`face2::fix_uv_trim_curves_notified`]). The
/// other geometry edits on the way (`EditParameterization` of the curves
/// `DropIsoCurve` builds, before any edge use owns them) still notify nobody.
///
/// # Errors
///
/// Those of [`create_uv_trim_curves`]; those of the notifications.
pub fn create_uv_trim_curves_notified(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    adjust_tolerances: bool,
    opt_uv_curves: Option<(&mut [Option<Curve>], &[OrientType])>,
    env: Option<&mut NotifyEnv<'_>>,
) -> Result<UvTrimCurveGaps> {
    create_uv_trim_curves_in(k, b, f, adjust_tolerances, opt_uv_curves, env, None)
}

/// Not upstream: [`create_uv_trim_curves`] with neither candidates nor tolerance edits, for
/// a caller that does not read the gaps. The loops `kept` holds and nothing has written
/// since are passed over (their trim curves exist and meet, so there is nothing to make or
/// mend); a loop found so is noted in it ([`KeptLoops`]).
///
/// # Errors
///
/// Those of [`create_uv_trim_curves`].
pub(crate) fn create_uv_trim_curves_keeping(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    kept: Option<&mut KeptLoops>,
) -> Result<()> {
    create_uv_trim_curves_in(k, b, f, false, None, None, kept).map(|_| ())
}

fn create_uv_trim_curves_in(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    adjust_tolerances: bool,
    opt_uv_curves: Option<(&mut [Option<Curve>], &[OrientType])>,
    env: Option<&mut NotifyEnv<'_>>,
    kept: Option<&mut KeptLoops>,
) -> Result<UvTrimCurveGaps> {
    // queried before the surface owner is cleared, as upstream: the surface is still
    // face-owned, so `GetSingularities`' approximation tolerance
    // (`SmTol::GetApproxTol3d(this)`) is the face's
    let pre = PreRescue {
        uv_domain: face2::uv_domain(b, f)?,
        srf_poles: surface_of(b, f)?
            .get_singularities_of_face(k, face2::tolerance(b, f)?, false, false)?
            .singular,
        srf_uv_domain: surface_of(b, f)?.natural_uv_domain_with_nurb(k)?,
    };
    let surface = surface_of(b, f)?;
    let rescue = face2::RescueSurfaceOwner::new(surface);
    if let Some(s) = b.face_mut(f)?.surface.as_mut() {
        s.set_owner(None);
    }
    // (recorded on the B-rep: a nested `smsurf_GetSurfaceCache` of the face's surface
    // then finds no face, so it does not build the face's UV trim curves itself)
    b.begin_surface_owner_cleared(f);
    let result =
        create_uv_trim_curves_body(k, b, f, adjust_tolerances, opt_uv_curves, &pre, env, kept);
    // SmRescueSurfaceOwner's destructor restores the owner on every return
    b.end_surface_owner_cleared(f);
    if let Some(s) = b.face_mut(f)?.surface.as_mut() {
        rescue.restore(s);
    }
    // the face's tolerance may have changed while the surface had no owner
    b.sync_face_surface_tolerance(f)?;
    result
}

/// The face and surface values `CreateUVTrimCurves` reads before it clears the surface
/// owner.
struct PreRescue {
    uv_domain: Extent2d,
    srf_poles: u32,
    srf_uv_domain: Extent2d,
}

#[allow(clippy::too_many_lines)] // one upstream routine
fn create_uv_trim_curves_body(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    adjust_tolerances: bool,
    mut opt_uv_curves: Option<(&mut [Option<Curve>], &[OrientType])>,
    pre: &PreRescue,
    mut env: Option<&mut NotifyEnv<'_>>,
    mut kept: Option<&mut KeptLoops>,
) -> Result<UvTrimCurveGaps> {
    let mut mean_cs_gap = 0.0;
    let mut max_cs_gap = 0.0_f64;
    let mut mean_cc_gap = 0.0;
    let mut max_cc_gap = 0.0_f64;
    let mut mean_3d_gap = 0.0;
    let mut max_3d_gap = 0.0_f64;
    let mut count_3d: u64 = 0;
    let mut total_dropped: u64 = 0;

    let PreRescue {
        uv_domain,
        srf_poles,
        srf_uv_domain,
    } = *pre;

    let loopuses = upward_loopuses(b, f)?;
    for lu in loopuses {
        if kept.as_deref().is_some_and(|kept| kept.holds(b, lu)) {
            continue;
        }
        let edgeuses = lu1::edgeuses(b, lu, None, None)?;
        // whether every edge use's trim curve starts where its clockwise neighbour's ends
        let mut ends_meet = true;
        for &eu in &edgeuses {
            total_dropped += 1;

            let Some(e) = eu1::edge(b, eu)? else {
                continue;
            };
            if eu1::uv_trim_curve(b, eu)?.0.is_some() {
                continue;
            }

            let mut found: Option<Curve> = None;
            if let Some((cands, orients)) = opt_uv_curves.as_mut() {
                let bb: &Brep = b;
                found = face2::find_best_uv_curve(k, bb, surface_of(bb, f)?, eu, cands, orients)?;

                if let Some(uv_curve) = found.take() {
                    if !adjust_tolerances || edge_curve(b, e)?.is_kind_of(CRV_ON_SURF_TYPE) {
                        // TRUE = delete existing UVTrimCurve (status ignored upstream)
                        ignore_status(eu1::set_uv_trim_curve(
                            b,
                            eu,
                            eu1::UvTrimCurveArg::New(Box::new(uv_curve)),
                            0.0,
                            true,
                            None,
                        ))?;
                        continue;
                    }

                    let r = eu2::check_and_set_uv_trim_curve(
                        k,
                        b,
                        eu,
                        uv_curve.clone(),
                        adjust_tolerances,
                        None,
                    )?;
                    if r.trim_replaced {
                        let d = r
                            .max_dist_to_surf
                            .ok_or_else(|| null("CreateUVTrimCurves: distance not set"))?;
                        mean_cs_gap += d;
                        max_cs_gap = smos_max(max_cs_gap, d);
                        continue;
                    }
                    found = Some(uv_curve);
                }
            }

            if found.is_some() {
                // TRUE = delete existing UVTrimCurve (status ignored upstream)
                ignore_status(eu1::set_uv_trim_curve(
                    b,
                    eu,
                    eu1::UvTrimCurveArg::Null,
                    0.0,
                    true,
                    None,
                ))?;
            }

            let (status, max_dist_to_surf) = get_or_create_uv_trim_curve(k, b, eu, true)?;
            status?;

            mean_cs_gap += smos_max(0.0, max_dist_to_surf); // This can come back -1.0.
            max_cs_gap = smos_max(max_cs_gap, max_dist_to_surf);
        }

        for &eu in &edgeuses {
            let cw = eu1::cw_edgeuse(b, eu)?
                .ok_or_else(|| null("CreateUVTrimCurves: edge use without CW edge use"))?;
            let vu = eu1::vertexuse(b, eu)?
                .ok_or_else(|| null("CreateUVTrimCurves: edge use without vertex use"))?;
            let v = vu1::vertex(b, vu)?
                .ok_or_else(|| null("CreateUVTrimCurves: vertex use without vertex"))?;

            let mut uv_pnt0 = normalized_evaluate(k, b, eu, 0.0, true, false)?.0;
            let mut uv_pnt1 = normalized_evaluate(k, b, cw, 1.0, true, false)?.0;

            let mut uv_gap_size = uv_pnt0.distance(uv_pnt1);

            let uv_scaled_zero = EFF_ZERO * (1.0 + uv_pnt0.max_dimension());
            let u_scaled_zero = EFF_ZERO * (1.0 + uv_pnt0.x.abs());
            let v_scaled_zero = EFF_ZERO * (1.0 + uv_pnt0.y.abs());
            let mut gap_at_pole = false;

            if uv_gap_size > uv_scaled_zero {
                ends_meet = false;
                let uv0 = Point2::new(uv_pnt0.x, uv_pnt0.y);
                let uv1 = Point2::new(uv_pnt1.x, uv_pnt1.y);

                let (u0, v0) =
                    srf_uv_domain.classify_point(uv0, u_scaled_zero, Some(v_scaled_zero));
                let (u1, v1) =
                    srf_uv_domain.classify_point(uv1, u_scaled_zero, Some(v_scaled_zero));
                let start = |t: ExtentPointType| {
                    matches!(t, ExtentPointType::Start | ExtentPointType::Both)
                };
                let end =
                    |t: ExtentPointType| matches!(t, ExtentPointType::End | ExtentPointType::Both);
                gap_at_pole = (srf_poles & SS_UMIN != 0 && start(u0) && start(u1))
                    || (srf_poles & SS_UMAX != 0 && end(u0) && end(u1))
                    || (srf_poles & SS_VMIN != 0 && start(v0) && start(v1))
                    || (srf_poles & SS_VMAX != 0 && end(v0) && end(v1));

                if !gap_at_pole {
                    let eu_edge = eu1::edge(b, eu)?
                        .ok_or_else(|| null("CreateUVTrimCurves: edge use without edge"))?;
                    let cw_edge = eu1::edge(b, cw)?
                        .ok_or_else(|| null("CreateUVTrimCurves: edge use without edge"))?;
                    // smos_4Max(a, b, c, d) = smos_Max(smos_Max(a, b), smos_Max(c, d))
                    let tol_3d = smos_max(
                        smos_max(brep_tolerance(b, f)?, b.vertex(v)?.tolerance),
                        smos_max(b.edge(eu_edge)?.tolerance, b.edge(cw_edge)?.tolerance),
                    );

                    // status ignored upstream, passed on by the fork
                    let fixed = face2::fix_uv_trim_curves_notified(
                        k,
                        b,
                        eu,
                        cw,
                        v,
                        tol_3d,
                        uv_gap_size,
                        &uv_domain,
                        env.as_deref_mut(),
                    )?;

                    if fixed {
                        uv_pnt0 = normalized_evaluate(k, b, eu, 0.0, true, false)?.0;
                        uv_pnt1 = normalized_evaluate(k, b, cw, 1.0, true, false)?.0;
                        uv_gap_size = uv_pnt0.distance(uv_pnt1);
                    }
                }
            }

            mean_cc_gap += if gap_at_pole { 0.0 } else { uv_gap_size };
            max_cc_gap = smos_max(max_cc_gap, uv_gap_size);

            // A tangent field has no positional endpoint to compare with a vertex.
            let e = eu1::edge(b, eu)?
                .ok_or_else(|| null("CreateUVTrimCurves: edge use without edge"))?;
            if !matches!(edge_curve(b, e)?.kind(), CurveKind::TangentField(_)) {
                let pnt_3d0 = normalized_evaluate(k, b, eu, 0.0, false, false)?.0;
                let gap_3d = pnt_3d0.distance(b.vertex(v)?.point);
                mean_3d_gap += gap_3d;
                count_3d += 1;
                max_3d_gap = smos_max(max_3d_gap, gap_3d);

                // Below twice the gap the check refuses the vertex: it is raised to twice the
                // gap padded so that the body check's own measure of the gap (on the read-back
                // body) passes too, `GAP_REMEASURE_ULPS`.
                if adjust_tolerances && b.vertex(v)?.tolerance < 2.0 * gap_3d {
                    let cover =
                        crate::geom::tol::vertex_tol_covering_gap(gap_3d, b.vertex(v)?.point);
                    vertex::set_tolerance(b, v, cover, true, true)?;
                }
            }
        }
        if let Some(kept) = kept.as_deref_mut() {
            if ends_meet {
                kept.keep(b, lu, &edgeuses);
            }
        }
    }

    let n = total_dropped as f64;
    Ok(UvTrimCurveGaps {
        mean_curve_surface_gap: mean_cs_gap / n,
        max_curve_surface_gap: max_cs_gap,
        mean_3d_vertex_gap: if count_3d == 0 {
            0.0
        } else {
            mean_3d_gap / count_3d as f64
        },
        max_3d_vertex_gap: max_3d_gap,
        mean_ps_curve_curve_gap: mean_cc_gap / n,
        max_ps_curve_curve_gap: max_cc_gap,
    })
}

// ---- degeneracy ---------------------------------------------------------------------------

/// The geometry behind the edge handles of [`is_degenerate`]'s classifications.
struct EdgeGeometry<'a> {
    b: &'a Brep,
}

impl ClassGeometry<EntityRef> for EdgeGeometry<'_> {
    fn curve(&self, o: EntityRef) -> Option<&Curve> {
        match o {
            EntityRef::Edge(e) => self.b.edge(e).ok()?.curve.as_ref(),
            _ => None,
        }
    }
    fn surface(&self, o: EntityRef) -> Option<&Surface> {
        match o {
            EntityRef::Face(f) => self.b.face(f).ok()?.surface.as_ref(),
            _ => None,
        }
    }
    fn volume(&self, _o: EntityRef) -> Option<&Volume> {
        None
    }
    fn point(&self, o: EntityRef) -> Option<Point3> {
        match o {
            EntityRef::Vertex(v) => Some(self.b.vertex(v).ok()?.point),
            _ => None,
        }
    }
    // the handles are the face's B-rep entities: the topology members
    // (`SmEdge::GetTolerance`, ...) read them there
    fn topology_entity(&self, o: EntityRef) -> Option<(&Brep, EntityRef)> {
        Some((self.b, o))
    }
    fn topology_handle(&self, e: EntityRef) -> Option<EntityRef> {
        Some(e)
    }
}

/// The curve objects of [`is_degenerate`]'s coincidence solutions (upstream passes the
/// edge curves): their natural intervals.
#[derive(Debug, Clone, Copy, PartialEq)]
struct CurveHandle(Extent1d);

impl SolutionObject for CurveHandle {
    fn kind(&self) -> ObjectKind {
        ObjectKind::Curve
    }
    fn natural_interval(&self) -> Option<Extent1d> {
        Some(self.0)
    }
}

/// `IsClosedSurfaceWithVertexLoops`: whether the face is a whole closed surface whose
/// only boundaries are isolated vertex loops (closed in U and V, or closed in one
/// direction with poles at both ends of the other). Isolated vertices do not trim a
/// closed surface to a smaller patch. `opt_face_props` (upstream default `None`) gives
/// the cached closure when it describes this face and stage 2 has set it.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id; those of the loop use queries, the
/// closure tests and the singularities.
pub fn is_closed_surface_with_vertex_loops<O: LoopObject>(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    opt_face_props: Option<&FaceProps<O>>,
) -> Result<bool> {
    let Some(fu) = b.face(f)?.faceuse else {
        return Ok(false);
    };
    let Some(surface) = face2::surface(b, f)? else {
        return Ok(false);
    };
    let loopuses = &b.faceuse(fu)?.loopuses;
    if loopuses.is_empty() {
        return Ok(false);
    }
    for &lu in loopuses {
        if !lu1::is_vertex_loopuse(b, lu)? {
            return Ok(false);
        }
    }

    // Stage 2 sets closure before calling HasSeamProblem, while its stage is 2a.
    if let Some(props) = opt_face_props {
        if props.face == Some(f)
            && props.has_surface
            && props.prop_stage >= PropStage::Stage2A
            && props.closed_surf != Tri::Unsure
        {
            return Ok(props.closed_surf == Tri::True);
        }
    }

    let domain = surface.natural_uv_domain_with_nurb(k)?;
    let face_tol = face2::tolerance(b, f)?;
    let xsect_tol = xsect_tol_3d_from_zones(k, face_tol, face_tol);
    let closed_u = surface
        .is_closed(k, &domain, SurfParamType::U, Some(xsect_tol), false)?
        .0;
    let closed_v = surface
        .is_closed(k, &domain, SurfParamType::V, Some(xsect_tol), false)?
        .0;
    let poles = surface
        .get_singularities_of_face(k, face_tol, false, false)?
        .singular;

    Ok((closed_u && closed_v)
        || (closed_u && (poles & SS_VMIN) != 0 && (poles & SS_VMAX) != 0)
        || (closed_v && (poles & SS_UMIN) != 0 && (poles & SS_UMAX) != 0))
}

/// `IsDegenerate`: whether every edge of the face is degenerate or completely
/// coincident with other edges of the face (all its boundaries within tolerance of
/// other boundaries). Unless `skip_quick_check`, a point stepped `2 * tol` into the
/// face from the first non-degenerate edge that classifies inside the face proves it
/// non-degenerate. `opt_zone_tol_3d` replaces the edge (and step) tolerances. Upstream
/// defaults: `false`, `None`.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id; [`SolidError::InvalidInput`] for an edge
/// without curve; those of the degeneracy tests; [`SolidError::Unported`] (the
/// classification of a curve, `intersect.curve_class_p4`; `NormalizedEvaluate`;
/// `InsertTopologyIntersections`). A failing coincidence check returns `false`, as
/// upstream.
#[allow(clippy::too_many_lines)] // one upstream routine
pub fn is_degenerate(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    skip_quick_check: bool,
    opt_zone_tol_3d: Option<f64>,
) -> Result<bool> {
    // A missing natural boundary does not make the retained closed surface a sliver.
    if is_closed_surface_with_vertex_loops::<EntityRef>(k, b, f, None)? {
        return Ok(false);
    }

    // return value
    let mut face_degenerate = true;

    // locals
    let mut non_degen_edgeuse: Option<EdgeuseId> = None;

    // get Face->edges
    let edges = face_edges(b, f)?;
    let mut classify: Vec<Option<CurveClassification<EntityRef>>> = Vec::new();

    // for every edge - check for degeneracy
    for &e in &edges {
        let interval = b.edge(e)?.interval;
        let edge_tol = b.edge(e)?.tolerance;
        let zone_tol = opt_zone_tol_3d.unwrap_or(edge_tol);

        // when edge is degenerate - its classification is NULL
        if edge_curve(b, e)?.is_degenerate(k, zone_tol, Some(&interval))? {
            classify.push(None);
        } else {
            classify.push(Some(curve_classification(
                k,
                EntityRef::Edge(e),
                &interval,
                None,
                edge_tol,
            )?));

            // init pNonDegenEdgeuse with 1st NonDegen Edge->Edgeuse connected to this face
            if non_degen_edgeuse.is_none() {
                non_degen_edgeuse = edge::upward_edgeuse_of_face(b, e, Some(f))?;
            }
        }
    }

    // no work - all Face->edges are degen
    let Some(non_degen_eu) = non_degen_edgeuse else {
        return Ok(true);
    };

    // 1st quick check - Step into face by 2*tol from 1st NonDegenEdge NearMidPt
    if !skip_quick_check {
        let face_zone_tol = face2::tolerance(b, f)?;
        let non_degen_edge = eu1::edge(b, non_degen_eu)?
            .ok_or_else(|| null("IsDegenerate: edge use without edge"))?;
        let edge_zone_tol = b.edge(non_degen_edge)?.tolerance;

        // evaluate pNonDegenEdgeuse OffsetIntoFace pt near EdgeMidPoint
        if let Some((uv_pt, uv_deriv)) =
            ignored(normalized_evaluate(k, b, non_degen_eu, 0.51, true, true))?
        {
            let uv_deriv = uv_deriv.unwrap_or(Vec3::UNDEF);
            // Rotate the UV derivative 90 degrees CCW: points 'inside' face.
            let mut uv_deriv = Vec3::new(-uv_deriv.y, uv_deriv.x, uv_deriv.z);

            // We have to get the magnitude of this vector in 3d.
            let uv_2d = Point2::new(uv_pt.x, uv_pt.y);
            let eval = ignored(surface_of(b, f)?.evaluate_1st_derivatives(k, uv_2d, false, false))?;
            if let Some((_srf_pt, su, sv)) = eval {
                // get 3d vector from edge pointing into face - sized to Edge 1st Deriv
                let vec_3d = su * uv_deriv.x + sv * uv_deriv.y;
                let len_3d = vec_3d.length();

                // when 3d vector length is larger than FaceZoneTol3d - resize it to
                // 2*FaceZoneTol3d and classify
                if len_3d > face_zone_tol {
                    uv_deriv *= match opt_zone_tol_3d {
                        Some(t) => 2.0 * t / len_3d,
                        None => 2.0 * face_zone_tol / len_3d,
                    };
                    let uv_test_pt = Point2::new(uv_pt.x + uv_deriv.x, uv_pt.y + uv_deriv.y);
                    let mut pc = PointClassification::<EntityRef>::new(face_zone_tol);
                    let classified = ignored(qf2::point_classify(
                        k,
                        b,
                        f,
                        uv_test_pt,
                        &mut pc,
                        qf2::PointClassifyOptions {
                            src_zone_tol_3d: edge_zone_tol,
                            do_boundary_intersections: false,
                            use_uv_classification: true,
                            ..qf2::PointClassifyOptions::default()
                        },
                    ))?;

                    // if the point classify is in the face - the face is not degenerate
                    if classified.is_some() && pc.point_class() == PointClassType::Face {
                        return Ok(false);
                    }
                }
            }
        }
    }

    // arrive here: Quick check was skipped or failed to identify the face as
    // NonDegenerate - find and mark every nonDegenerate edge/edge coincidence
    let mut coincidences = vec![false; edges.len()];

    // for every FaceEdge - check for coincidence with some other FaceEdge
    for ii in 0..edges.len() {
        let e1 = edges
            .get(ii)
            .copied()
            .ok_or_else(|| null("IsDegenerate: edge index"))?;
        let zone_tol1 = opt_zone_tol_3d.unwrap_or(b.edge(e1)?.tolerance);

        // skip degenerate edges
        if classify.get(ii).and_then(Option::as_ref).is_none() {
            continue;
        }

        // compare Edge1 with all other nonDegenerate edges for coincidence
        for jj in ii + 1..edges.len() {
            let e2 = edges
                .get(jj)
                .copied()
                .ok_or_else(|| null("IsDegenerate: edge index"))?;
            let zone_tol2 = opt_zone_tol_3d.unwrap_or(b.edge(e2)?.tolerance);
            let xsect_tol = xsect_tol_3d_from_zones(k, zone_tol1, zone_tol2);

            // skip degenerate edges or if they are both known to be coincident
            let c1 = coincidences.get(ii).copied().unwrap_or(false);
            let c2 = coincidences.get(jj).copied().unwrap_or(false);
            if classify.get(jj).and_then(Option::as_ref).is_none() || (c1 && c2) {
                continue;
            }

            // check for coincidence (the pre SM_TOLERANT_XSECT version, no snapping)
            let ivl1 = b.edge(e1)?.interval;
            let ivl2 = b.edge(e2)?.interval;
            let curve1 = edge_curve(b, e1)?;
            let curve2 = edge_curve(b, e2)?;
            let found = curve1.global_coincidence_checker(
                k,
                &ivl1,
                curve2,
                &ivl2,
                xsect_tol,
                false,
                [
                    Some(CurveHandle(curve1.natural_interval())),
                    Some(CurveHandle(curve2.natural_interval())),
                ],
            );

            // failure case - quit and return False as the do the least harm answer
            let found = match found {
                Ok(c) => c,
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Err(_) => return Ok(false),
            };

            // Solution objects are SmCurve pointers. For Compatibility with upcoming
            // calls switch solution objects from SmCurve to SmEdge pointers
            let solutions: Vec<Solution<EntityRef>> = found
                .solutions
                .iter()
                .map(|sol| Solution {
                    solution_type: sol.solution_type,
                    num_variables: sol.num_variables,
                    start: sol.start,
                    end: sol.end,
                    num_objects: sol.num_objects,
                    objects: {
                        let mut o = [None; MAX_TREES];
                        if let Some(x) = o.get_mut(0) {
                            *x = Some(EntityRef::Edge(e1));
                        }
                        if let Some(x) = o.get_mut(1) {
                            *x = Some(EntityRef::Edge(e2));
                        }
                        o
                    },
                    nodes: sol.nodes,
                    contact: sol.contact,
                    unique: sol.unique,
                    shared_contact: sol.shared_contact,
                    limit_root: sol.limit_root,
                })
                .collect();

            if !solutions.is_empty() {
                let geometry = EdgeGeometry { b };
                // insert any GlobalCoincidenceChecker() solutions into both curve
                // classifications
                let (left, right) = classify.split_at_mut(jj);
                let cc1 = left
                    .get_mut(ii)
                    .and_then(Option::as_mut)
                    .ok_or_else(|| null("IsDegenerate: classification"))?;
                let cc2 = right
                    .first_mut()
                    .and_then(Option::as_mut)
                    .ok_or_else(|| null("IsDegenerate: classification"))?;
                // statuses ignored upstream
                ignore_status(cc1.insert_topology_intersections(k, &geometry, &solutions, 0))?;
                ignore_status(cc2.insert_topology_intersections(k, &geometry, &solutions, 1))?;

                // done with this edge once it is completely coincident
                if cc1.is_coincident(k, &geometry, &ivl1, zone_tol1)? {
                    if let Some(c) = coincidences.get_mut(ii) {
                        *c = true;
                    }
                }
                if cc2.is_coincident(k, &geometry, &ivl2, zone_tol2)? {
                    if let Some(c) = coincidences.get_mut(jj) {
                        *c = true;
                    }
                }
            }
        }

        // when CrvClassification for pEdge1 is completely coincident
        let ivl1 = b.edge(e1)?.interval;
        let cc1 = classify
            .get(ii)
            .and_then(Option::as_ref)
            .ok_or_else(|| null("IsDegenerate: classification"))?;
        if !coincidences.get(ii).copied().unwrap_or(false)
            && cc1.is_coincident(k, &EdgeGeometry { b }, &ivl1, zone_tol1)?
        {
            if let Some(c) = coincidences.get_mut(ii) {
                *c = true;
            }
        }

        // If pEdge1 is not degenerate and not completely coincident the face is not
        // degenerate
        if !coincidences.get(ii).copied().unwrap_or(false) {
            face_degenerate = false;
            break;
        }
    }

    // all done
    Ok(face_degenerate)
}

// ---- face/face intersection ---------------------------------------------------------------

/// The objects [`face_intersect`]'s classifications refer to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IntersectObject {
    /// The surface/surface intersection curve at this index
    /// ([`FaceIntersection::cc_curves_3d`]).
    Curve(usize),
    /// The UV curve of intersection curve `.0` on this face (`.1 == false`) or the
    /// other face.
    UvCurve(usize, bool),
    /// The surface of a face. As for [`IntersectObject::UvCurve`], `.1` is the side:
    /// `false` for an object of this face's B-rep, `true` for one of the other face's
    /// (always `false` when both faces are in one B-rep).
    Surface(FaceId, bool),
    /// The 3D curve of an edge (`.1`: the side).
    EdgeCurve(EdgeId, bool),
    /// The UV trim curve stored on an edge use (`.1`: the side).
    Trim(EdgeuseId, bool),
    /// A topology entity (`.1`: the side).
    Topology(EntityRef, bool),
    /// A surface owned by no face, held by the adapter at this index: the
    /// `pOptIntersectionSurface` of `SmBrep::MergeCurvesOnSurface`
    /// ([`crate::topology::brep::p10::merge_curves_on_surface_through_surface`]).
    /// `IntersectObjects` resolves none; the adapter that holds such surfaces
    /// resolves them.
    FreeSurface(usize),
}

impl ClassObject for IntersectObject {
    fn class_kind(&self) -> ClassObjectKind {
        match self {
            Self::Curve(_) | Self::UvCurve(..) | Self::EdgeCurve(..) | Self::Trim(..) => {
                ClassObjectKind::Curve
            }
            Self::Surface(..) | Self::FreeSurface(_) => ClassObjectKind::Surface,
            Self::Topology(e, _) => e.class_kind(),
        }
    }
}

/// The options of [`face_intersect`]: which optional outputs are wanted.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[allow(clippy::struct_excessive_bools)] // upstream's optional output pointers
pub struct FaceIntersectOptions {
    /// `pOptThisUVCurves`.
    pub want_this_uv_curves: bool,
    /// `pOptOtherUVCurves`.
    pub want_other_uv_curves: bool,
    /// `pOpt3DPoints`.
    pub want_points: bool,
    /// `pOptThisCrvClasses`.
    pub want_this_classes: bool,
    /// `pOptOtherCrvClasses`.
    pub want_other_classes: bool,
    /// `pOptCC3DCrvs`, `pOptThisCCUVCrvs`, `pOptOtherCCUVCrvs`. The curves are returned
    /// also when either classification array is requested (the classifications index
    /// them).
    pub want_cc_curves: bool,
    /// `pbOptCoincidenceFlag`: whether the surfaces are known to be coincident (`None`:
    /// run the coincidence check).
    pub coincidence: Option<bool>,
}

/// The outputs of [`face_intersect`].
#[derive(Debug, Clone, Default)]
pub struct FaceIntersection {
    /// `r3DCurves`: the intersection curves lying in both faces.
    pub curves_3d: Vec<Curve>,
    /// `pOptThisUVCurves`: their UV curves on this face (when asked).
    pub this_uv_curves: Option<Vec<Option<Curve>>>,
    /// `pOptOtherUVCurves`: their UV curves on the other face (when asked).
    pub other_uv_curves: Option<Vec<Option<Curve>>>,
    /// `pOpt3DPoints`: single-point intersections (when asked).
    pub points_3d: Option<Vec<Point3>>,
    /// `pOptThisCrvClasses`: this face's classification of every surface/surface curve
    /// that yielded curves (when asked).
    pub this_classes: Option<Vec<CurveClassification<IntersectObject>>>,
    /// `pOptOtherCrvClasses`: the other face's classifications (when asked).
    pub other_classes: Option<Vec<CurveClassification<IntersectObject>>>,
    /// `pOptCC3DCrvs`: the surface/surface intersection curves (when asked).
    pub cc_curves_3d: Option<Vec<Curve>>,
    /// `pOptThisCCUVCrvs`: their UV curves on this surface (when asked).
    pub cc_this_uv_curves: Option<Vec<Option<Curve>>>,
    /// `pOptOtherCCUVCrvs`: their UV curves on the other surface (when asked).
    pub cc_other_uv_curves: Option<Vec<Option<Curve>>>,
}

/// The classification objects of [`face_intersect`] (also used by
/// `topology::brep::p7`'s `MergeSelfIntersectionCurves`).
pub struct IntersectObjects<'a> {
    /// The B-rep of this face (objects of side `false`).
    pub b: &'a Brep,
    /// The B-rep of the other face (objects of side `true`; `b` for one B-rep).
    pub other: &'a Brep,
    /// The side of the objects the classification callbacks name.
    pub side: bool,
    /// The curves behind [`IntersectObject::Curve`].
    pub curves_3d: &'a [Curve],
    /// The curves behind [`IntersectObject::UvCurve`] `(i, false)`.
    pub uv1: &'a [Option<Curve>],
    /// The curves behind [`IntersectObject::UvCurve`] `(i, true)`.
    pub uv2: &'a [Option<Curve>],
}

impl qf2::CurveOnClassifyObjects<IntersectObject> for IntersectObjects<'_> {
    fn face(&self, f: FaceId) -> IntersectObject {
        IntersectObject::Topology(EntityRef::Face(f), self.side)
    }
    fn vertex(&self, v: VertexId) -> IntersectObject {
        IntersectObject::Topology(EntityRef::Vertex(v), self.side)
    }
    fn edge(&self, e: EdgeId) -> IntersectObject {
        IntersectObject::Topology(EntityRef::Edge(e), self.side)
    }
    fn vertexuse(&self, vu: VertexuseId) -> IntersectObject {
        IntersectObject::Topology(EntityRef::Vertexuse(vu), self.side)
    }
    fn edgeuse(&self, eu: EdgeuseId) -> IntersectObject {
        IntersectObject::Topology(EntityRef::Edgeuse(eu), self.side)
    }
    fn edge_curve(&self, e: EdgeId) -> IntersectObject {
        IntersectObject::EdgeCurve(e, self.side)
    }
    fn trim_curve(&self, eu: EdgeuseId) -> IntersectObject {
        IntersectObject::Trim(eu, self.side)
    }
    fn face_surface(&self, f: FaceId) -> Option<IntersectObject> {
        Some(IntersectObject::Surface(f, self.side))
    }
    fn loop_id(&self, tgt_loop: IntersectObject) -> Option<LoopId> {
        match tgt_loop {
            IntersectObject::Topology(EntityRef::Loop(l), _) => Some(l),
            _ => None,
        }
    }
}

impl<'a> IntersectObjects<'a> {
    /// The B-rep of the objects of `side`.
    fn brep(&self, side: bool) -> &'a Brep {
        if side {
            self.other
        } else {
            self.b
        }
    }

    /// [`ClassGeometry::curve`] for the borrowed lifetime (a mutable adapter over the
    /// same objects answers from a view of its own fields).
    pub(crate) fn object_curve(&self, o: IntersectObject) -> Option<&'a Curve> {
        match o {
            IntersectObject::Curve(i) => self.curves_3d.get(i),
            IntersectObject::UvCurve(i, false) => self.uv1.get(i)?.as_ref(),
            IntersectObject::UvCurve(i, true) => self.uv2.get(i)?.as_ref(),
            IntersectObject::EdgeCurve(e, side) => self.brep(side).edge(e).ok()?.curve.as_ref(),
            IntersectObject::Trim(eu, side) => eu1::uv_trim_curve(self.brep(side), eu).ok()?.0,
            IntersectObject::Surface(..)
            | IntersectObject::Topology(..)
            | IntersectObject::FreeSurface(_) => None,
        }
    }

    /// [`ClassGeometry::surface`] for the borrowed lifetime.
    pub(crate) fn object_surface(&self, o: IntersectObject) -> Option<&'a Surface> {
        match o {
            IntersectObject::Surface(f, side) => self.brep(side).face(f).ok()?.surface.as_ref(),
            _ => None,
        }
    }

    /// [`ClassGeometry::topology_entity`] for the borrowed lifetime.
    pub(crate) fn object_entity(&self, o: IntersectObject) -> Option<(&'a Brep, EntityRef)> {
        match o {
            IntersectObject::Topology(e, side) => Some((self.brep(side), e)),
            _ => None,
        }
    }

    fn distinct_breps(&self) -> [&'a Brep; 2] {
        [self.b, self.other]
    }

    /// [`ClassGeometry::owner_entity`] for the borrowed lifetime.
    pub(crate) fn object_owner_entity(&self, owner: ObjectRef) -> Option<(&'a Brep, EntityRef)> {
        let same = core::ptr::eq(self.b, self.other);
        let breps = self.distinct_breps();
        let slice = if same { &breps[..1] } else { &breps[..] };
        if owner.type_code == edge::TYPE {
            for &b in slice {
                for e in b.edges().ids() {
                    let entity = EntityRef::Edge(e);
                    if b.geometry_owner_key(entity) == Some(owner)
                        || b.notify_serial().is_some_and(|s| {
                            crate::topology::brep::p3::topology_ref(s, entity) == owner
                        })
                    {
                        return Some((b, entity));
                    }
                }
            }
            let mut fallback = None;
            for &b in slice {
                for e in b.edges().ids() {
                    let actual = b.edge(e).ok().and_then(|r| r.curve.as_ref()?.owner());
                    if actual == Some(owner)
                        && crate::topology::brep::p1::default_edge_owner(b, e) == owner
                    {
                        if fallback.is_some() {
                            return None;
                        }
                        fallback = Some((b, EntityRef::Edge(e)));
                    }
                }
            }
            return fallback;
        }
        if owner.type_code == face2::TYPE {
            for &b in slice {
                for f in b.faces().ids() {
                    let entity = EntityRef::Face(f);
                    if b.geometry_owner_key(entity) == Some(owner)
                        || b.notify_serial().is_some_and(|s| {
                            crate::topology::brep::p3::topology_ref(s, entity) == owner
                        })
                    {
                        return Some((b, entity));
                    }
                }
            }
            let mut fallback = None;
            for &b in slice {
                for f in b.faces().ids() {
                    let actual = b.face(f).ok().and_then(|r| r.surface.as_ref()?.owner());
                    if actual == Some(owner)
                        && crate::topology::brep::p1::default_face_owner(b, f) == owner
                    {
                        if fallback.is_some() {
                            return None;
                        }
                        fallback = Some((b, EntityRef::Face(f)));
                    }
                }
            }
            return fallback;
        }
        None
    }

    /// [`ClassGeometry::owner_of`] for the borrowed lifetime.
    pub(crate) fn object_owner_of(&self, owner: ObjectRef) -> Option<ObjectRef> {
        if owner.type_code != eu1::TYPE {
            return None;
        }
        let same = core::ptr::eq(self.b, self.other);
        let breps = self.distinct_breps();
        let slice = if same { &breps[..1] } else { &breps[..] };
        let edge_owner_in = |b: &Brep, e: EdgeId| -> ObjectRef {
            b.geometry_owner_key(EntityRef::Edge(e))
                .or_else(|| b.edge(e).ok()?.curve.as_ref()?.owner())
                .unwrap_or_else(|| crate::topology::brep::p1::default_edge_owner(b, e))
        };
        for &b in slice {
            for eu in b.edgeuses().ids() {
                let entity = EntityRef::Edgeuse(eu);
                if b.notify_serial()
                    .is_some_and(|s| crate::topology::brep::p3::topology_ref(s, entity) == owner)
                {
                    let e = eu1::edge(b, eu).ok()??;
                    return Some(edge_owner_in(b, e));
                }
            }
        }
        let mut fallback = None;
        for &b in slice {
            for eu in b.edgeuses().ids() {
                let actual = b
                    .edgeuse(eu)
                    .ok()
                    .and_then(|r| r.uv_trim_curve.as_ref()?.owner());
                if actual == Some(owner) {
                    let e = eu1::edge(b, eu).ok()??;
                    if fallback.is_some() {
                        return None;
                    }
                    fallback = Some(edge_owner_in(b, e));
                }
            }
        }
        fallback
    }
}

impl ClassGeometry<IntersectObject> for IntersectObjects<'_> {
    fn classification_vertex_point(&self, o: IntersectObject) -> Option<Point3> {
        match o {
            IntersectObject::Topology(EntityRef::Vertex(v), side) => {
                self.brep(side).vertex(v).ok().map(|v| v.point)
            }
            _ => None,
        }
    }
    fn topology_zone_tol_3d(&self, o: IntersectObject) -> Option<f64> {
        match o {
            IntersectObject::Topology(EntityRef::Vertex(v), side) => {
                self.brep(side).vertex(v).ok().map(|v| v.tolerance)
            }
            IntersectObject::Topology(EntityRef::Edge(e), side) => {
                self.brep(side).edge(e).ok().map(|e| e.tolerance)
            }
            IntersectObject::Topology(EntityRef::Face(f), side) => {
                self.brep(side).face(f).ok().map(|f| f.tolerance)
            }
            _ => None,
        }
    }
    fn curve(&self, o: IntersectObject) -> Option<&Curve> {
        self.object_curve(o)
    }
    fn surface(&self, o: IntersectObject) -> Option<&Surface> {
        self.object_surface(o)
    }
    fn volume(&self, _o: IntersectObject) -> Option<&Volume> {
        None
    }
    fn point(&self, _o: IntersectObject) -> Option<Point3> {
        None
    }
    // the topology handles name entities of the B-rep of their side, so the face
    // queries of the interval classification (`SmFace::PointClassify`,
    // `FindVertexSector`, ...) reach them as upstream's pointers do
    fn topology_entity(&self, o: IntersectObject) -> Option<(&Brep, EntityRef)> {
        self.object_entity(o)
    }
    fn topology_handle(&self, e: EntityRef) -> Option<IntersectObject> {
        Some(IntersectObject::Topology(e, self.side))
    }
    fn topology_handle_in(&self, brep: &Brep, e: EntityRef) -> Option<IntersectObject> {
        // side `true` only for the other face's B-rep when it is a different one
        let side = !core::ptr::eq(brep, self.b);
        (!side || core::ptr::eq(brep, self.other)).then_some(IntersectObject::Topology(e, side))
    }
    fn brep_id(&self, brep: &Brep) -> Option<BrepId> {
        if core::ptr::eq(brep, self.b) {
            Some(BrepId::from_index(0))
        } else if core::ptr::eq(brep, self.other) {
            Some(BrepId::from_index(1))
        } else {
            None
        }
    }
    fn owner_entity(&self, owner: ObjectRef) -> Option<(&Brep, EntityRef)> {
        self.object_owner_entity(owner)
    }
    fn owner_of(&self, owner: ObjectRef) -> Option<ObjectRef> {
        self.object_owner_of(owner)
    }
}

/// [`IntersectObjects`] over the faces' B-reps lent mutably, for the curve
/// classifications' `ExtractGeometry`: its boundary point drops make the faces'
/// trimmed surface caches on the B-reps and keep them (`smsurf_GetSurfaceCache`, which
/// creates the faces' UV trim curves), as upstream does through its face pointers.
pub(crate) struct IntersectObjectsMut<'a> {
    /// The B-rep of this face.
    b: &'a mut Brep,
    /// The B-rep of the other face when it is a different one.
    other: Option<&'a mut Brep>,
    side: bool,
    curves_3d: &'a [Curve],
    uv1: &'a [Option<Curve>],
    uv2: &'a [Option<Curve>],
    /// Set when an edit lent a B-rep ([`ClassGeometryMut::topology_entity_mut`]).
    edited: bool,
}

impl<'a> IntersectObjectsMut<'a> {
    /// The objects of free 3D curves (`IntersectObject::Curve(i)` is `curves_3d[i]`)
    /// classified on a face of `b`, without UV curves.
    pub(crate) fn of_curves(b: &'a mut Brep, curves_3d: &'a [Curve]) -> Self {
        Self {
            b,
            other: None,
            side: false,
            curves_3d,
            uv1: &[],
            uv2: &[],
            edited: false,
        }
    }
}

impl IntersectObjectsMut<'_> {
    /// The shared view of the same objects.
    fn view(&self) -> IntersectObjects<'_> {
        let b: &Brep = self.b;
        IntersectObjects {
            b,
            other: self.other.as_deref().unwrap_or(b),
            side: self.side,
            curves_3d: self.curves_3d,
            uv1: self.uv1,
            uv2: self.uv2,
        }
    }
}

impl ClassGeometry<IntersectObject> for IntersectObjectsMut<'_> {
    fn classification_vertex_point(&self, o: IntersectObject) -> Option<Point3> {
        self.view().classification_vertex_point(o)
    }
    fn topology_zone_tol_3d(&self, o: IntersectObject) -> Option<f64> {
        self.view().topology_zone_tol_3d(o)
    }
    fn curve(&self, o: IntersectObject) -> Option<&Curve> {
        self.view().object_curve(o)
    }
    fn surface(&self, o: IntersectObject) -> Option<&Surface> {
        self.view().object_surface(o)
    }
    fn volume(&self, _o: IntersectObject) -> Option<&Volume> {
        None
    }
    fn point(&self, _o: IntersectObject) -> Option<Point3> {
        None
    }
    fn topology_entity(&self, o: IntersectObject) -> Option<(&Brep, EntityRef)> {
        self.view().object_entity(o)
    }
    fn topology_handle(&self, e: EntityRef) -> Option<IntersectObject> {
        self.view().topology_handle(e)
    }
    fn topology_handle_in(&self, brep: &Brep, e: EntityRef) -> Option<IntersectObject> {
        self.view().topology_handle_in(brep, e)
    }
    fn brep_id(&self, brep: &Brep) -> Option<BrepId> {
        self.view().brep_id(brep)
    }
    fn owner_entity(&self, owner: ObjectRef) -> Option<(&Brep, EntityRef)> {
        self.view().object_owner_entity(owner)
    }
    fn owner_of(&self, owner: ObjectRef) -> Option<ObjectRef> {
        self.view().object_owner_of(owner)
    }
}

impl ClassGeometryMut<IntersectObject> for IntersectObjectsMut<'_> {
    // the classification curves are the intersection's, which the drops do not edit
    fn curve_mut(&mut self, _o: IntersectObject) -> Option<&mut Curve> {
        None
    }
    fn topology_entity_mut(&mut self, o: IntersectObject) -> Option<(&mut Brep, EntityRef)> {
        self.edited = true;
        self.topology_entity_for_query(o)
    }
    fn topology_entity_for_query(&mut self, o: IntersectObject) -> Option<(&mut Brep, EntityRef)> {
        let IntersectObject::Topology(e, side) = o else {
            return None;
        };
        // side `true` is the other face's B-rep (this one when they are the same)
        let brep = match (side, self.other.as_deref_mut()) {
            (true, Some(other)) => other,
            _ => &mut *self.b,
        };
        Some((brep, e))
    }
}

impl qf2::CurveOnClassifyObjects<IntersectObject> for IntersectObjectsMut<'_> {
    fn face(&self, f: FaceId) -> IntersectObject {
        self.view().face(f)
    }
    fn vertex(&self, v: VertexId) -> IntersectObject {
        self.view().vertex(v)
    }
    fn edge(&self, e: EdgeId) -> IntersectObject {
        self.view().edge(e)
    }
    fn vertexuse(&self, vu: VertexuseId) -> IntersectObject {
        self.view().vertexuse(vu)
    }
    fn edgeuse(&self, eu: EdgeuseId) -> IntersectObject {
        self.view().edgeuse(eu)
    }
    fn edge_curve(&self, e: EdgeId) -> IntersectObject {
        self.view().edge_curve(e)
    }
    fn trim_curve(&self, eu: EdgeuseId) -> IntersectObject {
        self.view().trim_curve(eu)
    }
    fn face_surface(&self, f: FaceId) -> Option<IntersectObject> {
        self.view().face_surface(f)
    }
    fn loop_id(&self, tgt_loop: IntersectObject) -> Option<LoopId> {
        self.view().loop_id(tgt_loop)
    }
    fn direct_brep_boundary(&self) -> bool {
        true
    }
}

/// The classified face's B-rep: the other face's for side `true` when it is a
/// different one, else this face's.
impl qf2::FaceBrep for IntersectObjectsMut<'_> {
    fn brep(&self) -> &Brep {
        match (self.side, self.other.as_deref()) {
            (true, Some(other)) => other,
            _ => self.b,
        }
    }
}

impl qf2::CurveOnClassifyBrep<IntersectObject> for IntersectObjectsMut<'_> {
    fn brep_mut(&mut self) -> &mut Brep {
        match (self.side, self.other.as_deref_mut()) {
            (true, Some(other)) => other,
            _ => &mut *self.b,
        }
    }
}

/// Points at which [`cap_centre_within_tolerance`] measures a curve: the midpoints of
/// equal parameter steps, so no sample sits on a closed curve's joint.
const CAP_SAMPLES: u32 = 8;

/// The centre of the cap a crossing curve bounds, when the two surfaces stay within
/// `tol` of each other over the whole of it (not upstream; WR-79, #2412).
///
/// Near a contact the separation of the surfaces is to second order a quadratic `g`
/// whose zero set is the crossing curve. At a point of the curve the surfaces cross at
/// `theta` (`|grad g|`, the angle of their normals) and the curve bends with curvature
/// `kappa`; a closed level set of a quadratic is an ellipse, and the separation at its
/// centre is the geometric mean of `theta / (2 kappa)` at its two axis ends, so no larger
/// than that quotient's largest value along the curve. For a sphere of radius `R` cut
/// by a plane `gap` inside its tangent plane the quotient is `R sin(theta) / 2` over the
/// circle of radius `r = R sin(theta)`, which is `r^2 / (2 R)`, the cap height `gap` to
/// second order; for two spheres it is the sum of both caps.
///
/// When the quotient is within `tol` at every sample and the centre lies within `tol`
/// of both surfaces, the curve bounds a region where
/// the faces are coincident at that tolerance: at the B-rep's tolerance the contact is a
/// touch at the cap's centre, not a crossing. An edge on such a curve would join faces
/// that stay within tolerance of each other across a band `tol / theta` wide, far wider
/// than the cap, and the boolean cannot tell which side of it is which (#2412). The
/// centre is the curve's mean centre of curvature (the circle's own centre).
///
/// `None` as soon as one sample's quotient is above `tol`, or when the curve is straight,
/// cannot be evaluated or a surface point cannot be found there: the curve is then kept
/// as the intersector gave it. A surface's UV curve, when there is one, gives the guess
/// for the point's drop onto that surface.
///
/// # Errors
///
/// [`SolidError::Unported`] and a cancellation; every other failure is `None`.
fn cap_centre_within_tolerance(
    k: &Kernel,
    curve: &Curve,
    surfaces: [(&Surface, &Extent2d, Option<&Curve>, SideObject); 2],
    context: &mut SidedFaceServices<'_>,
    tol: f64,
) -> Result<Option<Point3>> {
    match cap_centre_samples(k, curve, surfaces, context, tol) {
        Ok(centre) => Ok(centre),
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Err(_) => Ok(None),
    }
}

/// Takes the centre from each piece in `centres` that is a piece of a longer closed loop. The rule of
/// [`cap_centre_within_tolerance`] reads one curve, and a domain side can cut a cap's worth off the
/// tip of a loop of any length (#39711: a ring's seam cut 0.005 mm off a loop 120 mm long; that end
/// became a point, which left the loop open). The curves that meet end to end are one loop. Its pieces
/// stay curves where it has one that bounds no cap and none of its ends is loose: a point in a loop
/// that is open anyway leaves it no worse. A curve no longer than `tol` is a point in it.
///
/// # Errors
///
/// Those of the evaluations.
fn keep_pieces_of_longer_loops(
    k: &Kernel,
    curves: &[Curve],
    types: &[TsectCurveType],
    centres: &mut [Option<Point3>],
    tol: f64,
) -> Result<()> {
    if centres.iter().all(Option::is_none) {
        return Ok(());
    }
    // each curve's ends, and the loop it is in
    let mut pieces: Vec<(Option<[Point3; 2]>, usize)> = Vec::new();
    for (i, (curve, kind)) in curves.iter().zip(types).enumerate() {
        let ivl = curve.natural_interval();
        let ends = [
            curve.evaluate_point(k, ivl.min())?,
            curve.evaluate_point(k, ivl.max())?,
        ];
        let [a, b] = ends;
        let open = *kind != TsectCurveType::Touching && a.distance(b) > tol;
        pieces.push((open.then_some(ends), i));
    }
    let mut loose = Vec::new();
    for i in 0..pieces.len() {
        let Some(&(Some(ends), _)) = pieces.get(i) else {
            continue;
        };
        for end in ends {
            let mut met = false;
            for j in (0..pieces.len()).filter(|j| *j != i) {
                let (Some(&(_, mine)), Some(&(Some(others), theirs))) =
                    (pieces.get(i), pieces.get(j))
                else {
                    continue;
                };
                if others.iter().any(|p| p.distance(end) <= tol) {
                    met = true;
                    for (_, of) in &mut pieces {
                        if *of == theirs {
                            *of = mine;
                        }
                    }
                }
            }
            if !met {
                loose.push(i);
            }
        }
    }
    let loop_of = |i: usize| pieces.get(i).map(|(_, of)| *of);
    let open: Vec<_> = loose.into_iter().filter_map(loop_of).collect();
    let long: Vec<_> = pieces
        .iter()
        .zip(centres.iter())
        .filter(|((ends, _), centre)| ends.is_some() && centre.is_none())
        .map(|((_, of), _)| *of)
        .collect();
    for ((_, of), centre) in pieces.iter().zip(centres) {
        if long.contains(of) && !open.contains(of) {
            *centre = None;
        }
    }
    Ok(())
}

/// The samples of [`cap_centre_within_tolerance`], with every failure an error.
fn cap_centre_samples(
    k: &Kernel,
    curve: &Curve,
    surfaces: [(&Surface, &Extent2d, Option<&Curve>, SideObject); 2],
    context: &mut SidedFaceServices<'_>,
    tol: f64,
) -> Result<Option<Point3>> {
    let ivl = curve.natural_interval();
    let mut centre = Vec3::new(0.0, 0.0, 0.0);
    for i in 0..CAP_SAMPLES {
        let s = (f64::from(i) + 0.5) / f64::from(CAP_SAMPLES);
        let d = curve.evaluate(k, ivl.min() + (ivl.max() - ivl.min()) * s, 2, false, false)?;
        let (Some(&point), Some(&d1), Some(&d2)) = (d.first(), d.get(1), d.get(2)) else {
            return Ok(None);
        };
        let speed2 = d1.length_squared();
        if speed2 <= EFF_ZERO {
            return Ok(None);
        }
        // the curvature vector, d2's part across the tangent over the squared speed
        let bend = (d2 - d1 * (d2.dot(d1) / speed2)) * (1.0 / speed2);
        let kappa = bend.length();
        if kappa <= EFF_ZERO {
            return Ok(None);
        }
        let mut normals = [Vec3::new(0.0, 0.0, 0.0); 2];
        for (&(surface, domain, uv_curve, handle), normal) in
            surfaces.iter().zip(normals.iter_mut())
        {
            let guess_uv = match uv_curve {
                Some(uv) => {
                    let uv_ivl = uv.natural_interval();
                    let p =
                        uv.evaluate_point(k, uv_ivl.min() + (uv_ivl.max() - uv_ivl.min()) * s)?;
                    Some(Point2::new(p.x, p.y))
                }
                None => None,
            };
            let options = DropPointOptions {
                guess_uv,
                ..DropPointOptions::default()
            };
            let drop = surface.drop_point_with_context(
                k,
                point,
                domain,
                &options,
                Some(handle),
                context,
            )?;
            if !drop.success {
                return Ok(None);
            }
            *normal = surface.evaluate_normal(k, drop.result_uv, Side::Left, Side::Left)?;
        }
        let [n1, n2] = normals;
        if n1.cross(n2).length() > 2.0 * kappa * tol {
            return Ok(None);
        }
        centre = centre + point + bend * (1.0 / (kappa * kappa));
    }
    // the cap's centre is a point of contact: within the tolerance of both surfaces (a
    // tangent curve, along which the surfaces do not cross, has its centre of curvature
    // far from them)
    let centre = centre * (1.0 / f64::from(CAP_SAMPLES));
    for &(surface, domain, _, handle) in &surfaces {
        let drop = surface.drop_point_with_context(
            k,
            centre,
            domain,
            &DropPointOptions::default(),
            Some(handle),
            context,
        )?;
        if !drop.success || drop.gap > tol {
            return Ok(None);
        }
    }
    Ok(Some(centre))
}

/// Not upstream (#15049): whether the crossing curve `crossing` of two faces' surfaces runs
/// beside their tangent curve `tangent` as the other edge of one contact, so that the two
/// are one contact at the tolerance `tol` and the crossing is no event.
///
/// Two surfaces tangent along a curve stay within the tolerance of each other across a
/// band about it, about `√(2ρτ)` wide for their relative radius of curvature `ρ`, and
/// a hair's overlap makes them cross again inside that band: the intersector then gives
/// the tangent curve and a crossing beside it, wherever the rounding of the surfaces puts
/// it (a cut whose profile has an arc running tangentially into a line, swept onto a face
/// that line sweeps onto, crossed it 9.4e-5 from the tangent curve, and the imprint failed).
/// Between two zeros of the surfaces' separation `g` a distance `D` apart, to second order
/// `g` is a quadratic, no larger than `θ D / 4` with `θ` the angle of the surfaces'
/// normals at the zeros (its slope there); where that is within `tol` the surfaces are
/// within the tolerance of each other all across the band, one contact, as the cap rule
/// reads a closed crossing ([`cap_centre_within_tolerance`]).
///
/// `D` is the curves' distance as wholes, proved on enclosures
/// ([`curve_runs_along`](crate::intersect::curve_class::p3::curve_runs_along)) at one and
/// a half times the largest distance of [`CAP_SAMPLES`] points of either from the other,
/// and at most a thousand times `tol` (the largest a local tolerance may be). `θ` is read
/// at the same samples of both curves, as the cap rule reads it, and at each sample the
/// band's middle (halfway to the other curve) must lie within `tol` of both surfaces
/// together, which a separation larger between the curves than the quadratic refuses.
/// These are readings, not an enclosure of the separation over the whole band (open). `false`
/// when a curve cannot be evaluated or a point dropped, or either reading fails.
///
/// # Errors
///
/// The unported and cancelled statuses of the evaluations and drops.
fn crossing_beside_tangent_contact(
    k: &Kernel,
    crossing: &Curve,
    tangent: &Curve,
    surfaces: &[(&Surface, Extent2d, SideObject); 2],
    context: &mut SidedFaceServices<'_>,
    tol: f64,
) -> Result<bool> {
    match crossing_beside_tangent_samples(k, crossing, tangent, surfaces, context, tol) {
        Ok(beside) => Ok(beside),
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Err(_) => Ok(false),
    }
}

/// The readings of [`crossing_beside_tangent_contact`], with every failure an error.
fn crossing_beside_tangent_samples(
    k: &Kernel,
    crossing: &Curve,
    tangent: &Curve,
    surfaces: &[(&Surface, Extent2d, SideObject); 2],
    context: &mut SidedFaceServices<'_>,
    tol: f64,
) -> Result<bool> {
    if tol.is_nan() || tol <= 0.0 {
        return Ok(false);
    }
    let mut apart: f64 = 0.0;
    let mut theta: f64 = 0.0;
    for (from, to) in [(crossing, tangent), (tangent, crossing)] {
        let ivl = from.natural_interval();
        let to_ivl = to.natural_interval();
        for i in 0..CAP_SAMPLES {
            let s = (f64::from(i) + 0.5) / f64::from(CAP_SAMPLES);
            let point = from.evaluate_point(k, ivl.min() + (ivl.max() - ivl.min()) * s)?;
            let near = to.drop_point(
                k,
                &to_ivl,
                point,
                None,
                0.0,
                None,
                crate::geom::global_solver::SolverOperation::Minimize,
            )?;
            if !near.success {
                return Ok(false);
            }
            apart = apart.max(near.distance);
            // the band's middle: the surfaces there within `tol` of each other (a point of
            // one within the sum of the two gaps of the other), so a separation that is not
            // quadratic across the band (larger between the curves than at them) refuses
            let mid = (point + to.evaluate_point(k, near.parameter)?) * 0.5;
            let mut band = 0.0;
            for &(surface, ref domain, handle) in surfaces {
                let drop = surface.drop_point_with_context(
                    k,
                    mid,
                    domain,
                    &DropPointOptions::default(),
                    Some(handle),
                    context,
                )?;
                if !drop.success {
                    return Ok(false);
                }
                band += drop.gap;
            }
            if band.is_nan() || band > tol {
                return Ok(false);
            }
            let mut normals = [Vec3::new(0.0, 0.0, 0.0); 2];
            for (&(surface, ref domain, handle), normal) in surfaces.iter().zip(normals.iter_mut())
            {
                let drop = surface.drop_point_with_context(
                    k,
                    point,
                    domain,
                    &DropPointOptions::default(),
                    Some(handle),
                    context,
                )?;
                if !drop.success {
                    return Ok(false);
                }
                *normal = surface.evaluate_normal(k, drop.result_uv, Side::Left, Side::Left)?;
            }
            let [n1, n2] = normals;
            theta = theta.max(n1.cross(n2).length());
        }
    }
    let reach = 1.5 * apart;
    // (a NaN reading refuses: every comparison below is false for it)
    let within = reach > 0.0 && reach <= 1000.0 * tol && theta * reach / 4.0 <= tol;
    if !within {
        return Ok(false);
    }
    crate::intersect::curve_class::p3::curve_runs_along(
        k,
        crossing,
        &crossing.natural_interval(),
        tangent,
        &tangent.natural_interval(),
        reach,
    )
}

/// Removes entry `ii` of each of the intersector's parallel lists that has one.
fn remove_intersection_entry(
    curves: &mut Vec<Curve>,
    uv1: &mut Vec<Option<Curve>>,
    uv2: &mut Vec<Option<Curve>>,
    types: &mut Vec<TsectCurveType>,
    ii: usize,
) {
    drop_entry(curves, ii);
    drop_entry(uv1, ii);
    drop_entry(uv2, ii);
    drop_entry(types, ii);
}

/// Drops entry `ii` of `list`, if it has one, keeping the others in order.
fn drop_entry<T>(list: &mut Vec<T>, ii: usize) {
    let mut at = 0;
    list.retain(|_| {
        let keep = at != ii;
        at += 1;
        keep
    });
}

/// `FaceIntersect`: the curves (and, when asked, points) where face `f` meets
/// `other`. Coincident surfaces (by `options.coincidence`, else
/// `SmSurface::CoincidenceCheck` within `approx_tol_3d`) give copies of both faces'
/// non-degenerate edge curves trimmed to their edges; otherwise the surfaces are
/// intersected (`GlobalSurfaceIntersect` over the face domains, angle tolerance
/// `crv_ang_tol_deg`). Each intersection curve is classified on both faces and the
/// pieces inside both are kept; touching points inside or on both faces are points.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id; [`SolidError::InvalidInput`] for a face
/// without surface; those of the intersection, copies and classifications;
/// [`SolidError::Unported`] (the curve classification constructor).
pub fn face_intersect(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    other: FaceId,
    approx_tol_3d: f64,
    crv_ang_tol_deg: f64,
    options: &FaceIntersectOptions,
) -> Result<FaceIntersection> {
    face_intersect_breps(
        k,
        FaceBreps::One(b),
        f,
        other,
        approx_tol_3d,
        crv_ang_tol_deg,
        options,
    )
}

/// The B-reps of the two faces of [`face_intersect_breps`]: one B-rep holding both,
/// or this face's and the other face's. They are lent mutably because the surface
/// intersection makes the faces' trimmed caches on them (`smsurf_GetSurfaceCache`,
/// which creates the faces' UV trim curves).
#[derive(Debug)]
pub enum FaceBreps<'a> {
    /// Both faces are of this B-rep.
    One(&'a mut Brep),
    /// This face's B-rep and the other face's.
    Two(&'a mut Brep, &'a mut Brep),
}

/// [`face_intersect`] of face `this.1` of B-rep `this.0` and face `other.1` of B-rep
/// `other.0` (upstream's faces reach their B-reps through their pointers). The
/// classification objects of the other face are of side `true` when the B-reps
/// differ (see [`IntersectObject`]); with one B-rep this is [`face_intersect`].
///
/// # Errors
///
/// Those of [`face_intersect`].
pub fn face_intersect_breps(
    k: &Kernel,
    breps: FaceBreps<'_>,
    f: FaceId,
    other: FaceId,
    approx_tol_3d: f64,
    crv_ang_tol_deg: f64,
    options: &FaceIntersectOptions,
) -> Result<FaceIntersection> {
    face_intersect_breps_cached(
        k,
        breps,
        f,
        other,
        approx_tol_3d,
        crv_ang_tol_deg,
        options,
        [None, None],
    )
}

/// What [`face_intersect_breps_cached`] learns of one B-rep's faces and keeps for its next
/// call on the same unchanged B-rep.
#[derive(Default)]
pub struct FaceIntersectCaches {
    /// The trimmed surface caches the surface intersection makes on the faces
    /// (`smsurf_GetSurfaceCache`; upstream keeps them on the surfaces).
    surfaces: FaceCaches,
    /// Not upstream: whether each face has a seam edge ([`qf2::face_has_seam`]), so that
    /// a face is scanned once for all the faces it meets, not once for each (#18705).
    seams: BTreeMap<FaceId, Option<bool>>,
    /// Not upstream: per-face 3D vertex/edge spatial boundary indices reused across
    /// `curve_on_classify` calls on the same seam-free face (`FaceTopologyStamps` guarded).
    boundaries: BTreeMap<FaceId, qf2::FaceBoundaryCacheEntry>,
}

impl core::fmt::Debug for FaceIntersectCaches {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("FaceIntersectCaches")
            .field("surfaces", &self.surfaces.len())
            .field("seams", &self.seams)
            .field("boundaries", &self.boundaries.len())
            .finish()
    }
}

impl FaceIntersectCaches {
    /// No caches.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Drops every cache: the B-rep they were made on may have changed.
    pub fn clear(&mut self) {
        self.surfaces.clear();
        self.seams.clear();
        self.boundaries.clear();
    }

    /// Whether face `f` of `b` has a seam edge, kept for the next ask.
    fn face_has_seam(&mut self, k: &Kernel, b: &Brep, f: FaceId) -> Option<bool> {
        *self
            .seams
            .entry(f)
            .or_insert_with(|| qf2::face_has_seam(k, b, f))
    }
}

/// Whether face `f` of `b` has a seam edge: from `caches` when they hold it, and kept
/// there when they are given.
fn cached_face_has_seam(
    k: &Kernel,
    caches: Option<&mut FaceIntersectCaches>,
    b: &Brep,
    f: FaceId,
) -> Option<bool> {
    match caches {
        Some(c) => c.face_has_seam(k, b, f),
        None => qf2::face_has_seam(k, b, f),
    }
}

/// [`face_intersect_breps`] keeping what it learns of the lent B-reps' faces in
/// `face_caches` (this face's B-rep's, then the other face's; the second is unused with
/// [`FaceBreps::One`]) for the next call on the same unchanged B-reps: the trimmed
/// surface caches the surface intersection makes, as upstream keeps each face's cache on
/// its surface, and whether each face has a seam edge. The caches must have been made on
/// the B-rep they are given with, and the B-rep must not have changed since.
///
/// # Errors
///
/// Those of [`face_intersect`].
#[allow(clippy::too_many_lines)] // one upstream routine
#[allow(clippy::too_many_arguments)]
pub fn face_intersect_breps_cached(
    k: &Kernel,
    breps: FaceBreps<'_>,
    f: FaceId,
    other: FaceId,
    approx_tol_3d: f64,
    crv_ang_tol_deg: f64,
    options: &FaceIntersectOptions,
    mut face_caches: [Option<&mut FaceIntersectCaches>; 2],
) -> Result<FaceIntersection> {
    let (this_brep, mut other_brep) = match breps {
        FaceBreps::One(b) => (b, None),
        FaceBreps::Two(b, ob) => (b, Some(ob)),
    };
    // the other face's objects name its own B-rep when it is not this one
    let other_side = other_brep.is_some();
    // read shared until the surface intersection lends the B-reps
    let b: &Brep = this_brep;
    let ob: &Brep = other_brep.as_deref().unwrap_or(b);
    let mut out = FaceIntersection {
        this_uv_curves: options.want_this_uv_curves.then(Vec::new),
        other_uv_curves: options.want_other_uv_curves.then(Vec::new),
        points_3d: options.want_points.then(Vec::new),
        this_classes: options.want_this_classes.then(Vec::new),
        other_classes: options.want_other_classes.then(Vec::new),
        ..FaceIntersection::default()
    };

    let use_surface_edges = [true, true];
    let ang_tol_rad = crv_ang_tol_deg * PI / 180.0;
    let other_zone_tol = face2::tolerance(ob, other)?;
    let this_zone_tol = face2::tolerance(b, f)?;
    let zone_tol = smos_max(this_zone_tol, other_zone_tol);

    let mut curves_3d: Vec<Curve> = Vec::new();
    let mut uv_curves1: Vec<Option<Curve>> = Vec::new();
    let mut uv_curves2: Vec<Option<Curve>> = Vec::new();
    let mut curve_types: Vec<TsectCurveType> = Vec::new();
    let mut curve_own_edges: Vec<Option<(usize, EdgeId)>> = Vec::new();
    // (not upstream, #13645) each edge copy's side and its edge's tolerance, as
    // `curve_own_edges`
    let mut curve_edge_tols: Vec<Option<(usize, f64)>> = Vec::new();

    let (are_coincident, coinc_dist) = if let Some(c) = options.coincidence {
        (c, 0.0)
    } else {
        // run the Coincidence checker
        coincidence_check(k, surface_of(b, f)?, surface_of(ob, other)?, approx_tol_3d)?
    };

    let mut have_curves = false;
    if are_coincident && coinc_dist < approx_tol_3d {
        have_curves = true;
        // (not upstream) an edge whose box lies apart from the other face's box lies inside
        // no part of it, and its classification on both faces keeps nothing: it is left out.
        // Upstream classifies every edge of each face on both, the other face's edges again
        // for each face it is paired with, so a 2D boolean of one face of n edges against m
        // small faces classified n·m curves, each against all n edges. A box that cannot be
        // computed, or holds nothing, rules nothing out.
        let reach = smos_max(approx_tol_3d, zone_tol);
        let face_box = |fb: &Brep, face: FaceId| {
            crate::query::face::p1::calculate_bounding_box(k, fb, face, false)
                .ok()
                .filter(|x| !x.has_negative_volume())
        };
        let boxes = [face_box(ob, other), face_box(b, f)];
        let distinct_faces = other_side || f != other;
        'faces: for (side_idx, ((fb, face), apart_from)) in
            [(b, f), (ob, other)].into_iter().zip(boxes).enumerate()
        {
            for e in face_edges(fb, face)? {
                if let Some(far) = &apart_from {
                    if edge_box(k, fb, e).is_some_and(|x| x.are_disjoint(far, reach)) {
                        continue;
                    }
                }
                let edge_crv = edge_curve(fb, e)?;
                if edge_crv.is_degenerate(k, EFF_ZERO, None)? {
                    continue;
                }
                let mut new_crv = match edge_crv.copy(k) {
                    Ok(c) => c,
                    Err(e) if e.is_unported_or_cancelled() => return Err(e),
                    Err(_) => {
                        have_curves = false;
                        break 'faces;
                    }
                };
                let mut interval = fb.edge(e)?.interval;
                // may snap sIvl by tol to existing knots (status ignored upstream, passed
                // on by the fork)
                new_crv.trim(k, &mut interval, TrimMode::Notify)?;
                curves_3d.push(new_crv);
                uv_curves1.push(None);
                uv_curves2.push(None);
                curve_types.push(TsectCurveType::RegionBoundary);
                curve_own_edges.push(distinct_faces.then_some((side_idx, e)));
                curve_edge_tols.push(distinct_faces.then_some((side_idx, edge::tolerance(fb, e)?)));
                k.work_counters.add_coincident_curve_classified();
            }
        }
    }

    // (not upstream) the curves are the faces' own edge curves, known to their tolerance;
    // an intersection curve is known as far as the two surfaces' angle fixes it
    let curves_are_edges = have_curves;
    let [this_native_support, other_native_support] = if curves_are_edges {
        [None, None]
    } else {
        [
            crate::surface::implicit::AnalyticSupport::of(surface_of(b, f)?),
            crate::surface::implicit::AnalyticSupport::of(surface_of(ob, other)?),
        ]
    };
    // (not upstream, #18705) whether each face has a seam edge, read once from the kept
    // caches (scanned once for each face while its B-rep is unchanged) and again only
    // after an edit of the B-reps
    let mut seams: Option<[Option<bool>; 2]> = None;
    if !have_curves {
        // the surfaces reach their faces' caches through the B-reps
        // (smsurf_GetSurfaceCache); exact evaluation copies, as the caches are made
        // on the B-reps meanwhile
        let mut surface = surface_of(b, f)?.clone_for_evaluation()?;
        let mut other_copy = surface_of(ob, other)?.clone_for_evaluation()?;
        // the copies reach their faces, whose tolerances (`GetFace()->GetTolerance()`,
        // read by the plane/plane intersector's boxes) were read above
        surface.set_owner_zone_tol_3d(Some(this_zone_tol));
        other_copy.set_owner_zone_tol_3d(Some(other_zone_tol));
        // a face intersected with itself intersects one surface object with itself
        // (the intersectors compare the two surfaces by identity)
        let other_surface = if !other_side && other == f {
            &surface
        } else {
            &other_copy
        };
        let (domain, other_domain) = (face2::uv_domain(b, f)?, face2::uv_domain(ob, other)?);
        let [this_caches, other_caches] = &mut face_caches;
        let taken = |slot: &mut Option<&mut FaceIntersectCaches>| {
            slot.as_deref_mut()
                .map(|c| core::mem::take(&mut c.surfaces))
                .unwrap_or_default()
        };
        let mut services = vec![BrepFaceServices::with_caches(this_brep, taken(this_caches))];
        if let Some(ob) = other_brep.as_deref_mut() {
            services.push(BrepFaceServices::with_caches(ob, taken(other_caches)));
        }
        let other_index = usize::from(other_side);
        let this_handle = SideObject(0, CacheObject::Surface(f));
        let other_handle = SideObject(other_index, CacheObject::Surface(other));
        let mut sided = SidedFaceServices(services);
        k.caches.side_pieces.take_lost();
        let step: Result<()> = (|| {
            let r = surface.global_surface_intersect_with_context(
                k,
                [Some(this_handle), Some(other_handle)],
                &mut sided,
                &domain,
                other_surface,
                &other_domain,
                use_surface_edges,
                Some(approx_tol_3d),
                Some(ang_tol_rad),
            )?;
            curves_3d = r.curves_3d;
            uv_curves1 = r.surface1_uv_curves;
            uv_curves2 = r.surface2_uv_curves;
            curve_types = r.curve_types;
            curve_own_edges.clear();
            curve_edge_tols.clear();

            // A crossing curve that bounds a cap within the tolerance is a touch at the
            // B-rep's tolerance (not upstream; WR-79, #2412): it becomes the touching point at
            // the cap's centre, once for all the pieces of one cap.
            //
            // Supported analytic and plane/B-spline pairs are decided by the proved interval
            // enclosure (`cap_enclosure::enclose_cap`); pair kinds without an enclosure yet
            // (such as B-spline/B-spline), caps across a B-spline's seam and blends without a
            // certified bound fall through explicitly to the legacy sampled check.
            let mut patches = PairPatches::default();
            let mut centres = Vec::new();
            let mut proved = false;
            for ii in 0..curves_3d.len() {
                let touching = curve_types.get(ii) == Some(&TsectCurveType::Touching);
                centres.push(match curves_3d.get(ii) {
                    Some(curve) if !touching => {
                        let uv1 = uv_curves1.get(ii).and_then(Option::as_ref);
                        let uv2 = uv_curves2.get(ii).and_then(Option::as_ref);
                        let mut enclose = |breps: &mut CapBreps<'_>| {
                            enclose_cap(
                                k,
                                breps,
                                [f, other],
                                [&surface, other_surface],
                                [uv1, uv2],
                                &mut patches,
                                approx_tol_3d,
                            )
                        };
                        let verdict = match sided.0.as_slice() {
                            [one] => one.with_brep_mut(|b| enclose(&mut CapBreps::One(b)))?,
                            [one, two] => one.with_brep_mut(|b| {
                                two.with_brep_mut(|ob| enclose(&mut CapBreps::Two(b, ob)))
                            })?,
                            _ => CapVerdict::Unsupported,
                        };
                        match verdict {
                            CapVerdict::Collapse(centre) => {
                                k.work_counters.add_cap_enclosure_collapsed();
                                proved = true;
                                Some(centre)
                            }
                            CapVerdict::KeepCrossing => {
                                k.work_counters.add_cap_enclosure_proved_crossing();
                                None
                            }
                            // the faces lie within the tolerance of each other there, so a boolean
                            // that is refused may take it as a touch (tangency-labs/solidcraft#41500)
                            CapVerdict::CutByTrim(centre) => {
                                k.work_counters.add_cap_enclosure_proved_crossing();
                                k.contact_readings().closes_kept_cap().then_some(centre)
                            }
                            CapVerdict::TrimUndecided(centre) => {
                                k.work_counters.add_cap_enclosure_undecided();
                                k.contact_readings().closes_kept_cap().then_some(centre)
                            }
                            CapVerdict::Undecided => {
                                k.work_counters.add_cap_enclosure_undecided();
                                None
                            }
                            CapVerdict::Unsupported => cap_centre_within_tolerance(
                                k,
                                curve,
                                [
                                    (&surface, &domain, uv1, this_handle),
                                    (other_surface, &other_domain, uv2, other_handle),
                                ],
                                &mut sided,
                                approx_tol_3d,
                            )?,
                        }
                    }
                    _ => None,
                });
            }
            let pieces = &k.caches.side_pieces;
            // (a cap that is proved stays one)
            if pieces.wanted() && !proved {
                let mut kept = centres.clone();
                match keep_pieces_of_longer_loops(k, &curves_3d, &curve_types, &mut kept, zone_tol)
                {
                    Err(e) if pieces.are_joined() || e.is_cancelled() => return Err(e),
                    // (nothing told, and only the second try asks)
                    Err(_) => {}
                    Ok(()) => {
                        let mut both = kept.iter().zip(&centres);
                        if pieces.join(both.any(|(a, b)| a.is_some() != b.is_some())) {
                            centres = kept;
                        }
                    }
                }
            }
            let mut caps: Vec<Point3> = Vec::new();
            let mut centres = centres.into_iter();
            let mut ii = 0;
            while ii < curves_3d.len() {
                let Some(centre) = centres.next().flatten() else {
                    ii += 1;
                    continue;
                };
                if caps.iter().any(|c| c.distance(centre) <= approx_tol_3d) {
                    // another piece of a cap already made a point
                    remove_intersection_entry(
                        &mut curves_3d,
                        &mut uv_curves1,
                        &mut uv_curves2,
                        &mut curve_types,
                        ii,
                    );
                    continue;
                }
                caps.push(centre);
                let point = BSplineCurve::create_degenerate_curve(3, centre)?;
                if let Some(slot) = curves_3d.get_mut(ii) {
                    *slot = Curve::from(point);
                }
                for uv in [&mut uv_curves1, &mut uv_curves2] {
                    if let Some(slot) = uv.get_mut(ii) {
                        *slot = None;
                    }
                }
                if let Some(slot) = curve_types.get_mut(ii) {
                    *slot = TsectCurveType::Touching;
                }
                ii += 1;
            }

            // (not upstream, #15049) a crossing beside a tangent curve of the same contact goes
            let surfaces = [
                (&surface, domain, this_handle),
                (other_surface, other_domain, other_handle),
            ];
            let mut ii = 0;
            while ii < curves_3d.len() {
                let crossing = matches!(
                    curve_types.get(ii),
                    Some(TsectCurveType::Crossing | TsectCurveType::NearTangent)
                );
                let mut beside = false;
                if crossing {
                    for (jj, keep) in curves_3d.iter().enumerate() {
                        if jj == ii || curve_types.get(jj) != Some(&TsectCurveType::Tangent) {
                            continue;
                        }
                        let Some(drop) = curves_3d.get(ii) else {
                            break;
                        };
                        if crossing_beside_tangent_contact(
                            k, drop, keep, &surfaces, &mut sided, zone_tol,
                        )? {
                            beside = true;
                            break;
                        }
                    }
                }
                if beside {
                    remove_intersection_entry(
                        &mut curves_3d,
                        &mut uv_curves1,
                        &mut uv_curves2,
                        &mut curve_types,
                        ii,
                    );
                    continue;
                }
                ii += 1;
            }
            Ok(())
        })();
        // hand the caches back for the next call
        for (service, slot) in sided.0.into_iter().zip(face_caches.iter_mut()) {
            if let Some(slot) = slot.as_deref_mut() {
                slot.surfaces = service.into_caches();
            }
        }
        step?;
        // (not upstream, #39711) a body cut without a curve its faces are known to cross in is
        // wrong; one that runs where either face is cut away is none of theirs
        for point in k.caches.side_pieces.take_lost() {
            let ob = other_brep.as_deref_mut();
            let tols = [this_zone_tol, other_zone_tol].map(|tol| smos_max(tol, approx_tol_3d));
            if lies_on_both(k, this_brep, ob, [f, other], point, tols)? {
                return Err(SolidError::intersect(
                    "FaceIntersect",
                    crate::error::intersect::IntersectFailure::Defect {
                        why: "a point beside a seam was found on both faces, so they cross there, \
                              and the trace from it lost that crossing",
                    },
                ));
            }
        }
    }
    for (ii, curve) in curves_3d.iter().enumerate() {
        let curve_type = curve_types
            .get(ii)
            .copied()
            .ok_or_else(|| null("FaceIntersect: fewer curve types than curves"))?;
        if curve_type == TsectCurveType::Touching {
            let Some(points) = out.points_3d.as_mut() else {
                continue;
            };
            // status ignored upstream, passed on by the fork
            let point = curve.evaluate_point(k, 0.5)?;
            // `Point3DClassify` on both faces, in place on their own B-reps
            let tols = [this_zone_tol, other_zone_tol];
            let ob = other_brep.as_deref_mut();
            if lies_on_both(k, this_brep, ob, [f, other], point, tols)? {
                points.push(point);
            }
            continue;
        }

        let uv1 = uv_curves1
            .get(ii)
            .and_then(Option::as_ref)
            .map(|_| IntersectObject::UvCurve(ii, false));
        let uv2 = uv_curves2
            .get(ii)
            .and_then(Option::as_ref)
            .map(|_| IntersectObject::UvCurve(ii, true));
        let ivl = curve.natural_interval();
        let mut cc1 = curve_classification(k, IntersectObject::Curve(ii), &ivl, uv1, zone_tol)?;
        let mut cc2 = curve_classification(k, IntersectObject::Curve(ii), &ivl, uv2, zone_tol)?;
        // (not upstream, #13645) a tolerant edge copied from one face lies off the other
        // face's surface as far as its tolerance allows: it meets that face's edges within
        // both edges' tolerances, as two edges do, or its crossings there are missed
        if let Some((side, tol)) = curve_edge_tols.get(ii).copied().flatten() {
            if side == 1 {
                cc1.set_source_edge_zone(Some(tol));
            } else {
                cc2.set_source_edge_zone(Some(tol));
            }
        }
        if seams.is_none() {
            // the other face's caches are its own B-rep's, or this one's for one B-rep
            let [this_caches, other_caches] = &mut face_caches;
            let this_seam = cached_face_has_seam(k, this_caches.as_deref_mut(), this_brep, f);
            let other_seam = match other_brep.as_deref() {
                Some(ob) => cached_face_has_seam(k, other_caches.as_deref_mut(), ob, other),
                None => cached_face_has_seam(k, this_caches.as_deref_mut(), this_brep, other),
            };
            seams = Some([this_seam, other_seam]);
        }
        let face_seams = seams.unwrap_or([None, None]);
        if !curves_are_edges {
            if let Some(support) = other_native_support {
                cc1.set_native_foreign_support(
                    IntersectObject::Topology(EntityRef::Face(f), false),
                    support,
                    other_zone_tol,
                );
            }
            if let Some(support) = this_native_support {
                cc2.set_native_foreign_support(
                    IntersectObject::Topology(EntityRef::Face(other), other_side),
                    support,
                    this_zone_tol,
                );
            }
            let reach = intersection_curve_reach(
                k,
                [
                    (&*this_brep, f),
                    (other_brep.as_deref().unwrap_or(this_brep), other),
                ],
                curve,
                &ivl,
                xsect_tol3d(k, zone_tol),
                face_seams,
            )?;
            cc1.set_source_reach(reach);
            cc2.set_source_reach(reach);
        }

        // (WR-647) each classification names the other face, whose surface with the
        // classifying face's neighbours across an edge decides a tangency on that edge
        cc1.set_tangency_partner(Some(IntersectObject::Topology(
            EntityRef::Face(other),
            other_side,
        )));
        cc2.set_tangency_partner(Some(IntersectObject::Topology(EntityRef::Face(f), false)));
        let own_edge_0 = curve_own_edges
            .get(ii)
            .copied()
            .flatten()
            .and_then(|(s, e)| (s == 0).then_some(e));
        let own_edge_1 = curve_own_edges
            .get(ii)
            .copied()
            .flatten()
            .and_then(|(s, e)| (s == 1).then_some(e));
        let eager_boundary = curves_3d.len() >= 2;
        let [this_seam, other_seam] = face_seams;
        // the classifications' lazy face queries (UV trim curves, gap caches, tolerance
        // growth) edit the faces' own B-reps, as upstream's; they are queries, so the
        // kept face caches stay (`FaceBoundaryIndex` verifies `FaceTopologyStamps` on use)
        {
            let [this_caches, _] = &mut face_caches;
            let idx1 = if k.memoize_curve_caches && this_seam == Some(false) && own_edge_0.is_none()
            {
                match this_caches.as_deref_mut() {
                    Some(c) => qf2::get_or_build_face_boundary(
                        &mut c.boundaries,
                        k,
                        this_brep,
                        f,
                        eager_boundary,
                        false,
                    )?,
                    None => None,
                }
            } else {
                None
            };
            let mut objects = IntersectObjectsMut {
                b: &mut *this_brep,
                other: other_brep.as_deref_mut(),
                side: false,
                curves_3d: &curves_3d,
                uv1: &uv_curves1,
                uv2: &uv_curves2,
                edited: false,
            };
            qf2::curve_on_classify_mut_with_seams_and_own_edge_and_index(
                k,
                f,
                &mut objects,
                true,
                &mut cc1,
                false,
                false,
                true,
                this_seam,
                own_edge_0,
                idx1,
            )?;
        }
        {
            let [this_caches, other_caches] = &mut face_caches;
            let idx2 =
                if k.memoize_curve_caches && other_seam == Some(false) && own_edge_1.is_none() {
                    let (cache_slot, target_brep): (Option<&mut FaceIntersectCaches>, &Brep) =
                        match other_brep.as_deref() {
                            Some(ob) => (other_caches.as_deref_mut(), ob),
                            None => (this_caches.as_deref_mut(), this_brep),
                        };
                    match cache_slot {
                        Some(c) => qf2::get_or_build_face_boundary(
                            &mut c.boundaries,
                            k,
                            target_brep,
                            other,
                            eager_boundary,
                            false,
                        )?,
                        None => None,
                    }
                } else {
                    None
                };
            let mut objects = IntersectObjectsMut {
                b: &mut *this_brep,
                other: other_brep.as_deref_mut(),
                side: other_side,
                curves_3d: &curves_3d,
                uv1: &uv_curves1,
                uv2: &uv_curves2,
                edited: false,
            };
            qf2::curve_on_classify_mut_with_seams_and_own_edge_and_index(
                k,
                other,
                &mut objects,
                true,
                &mut cc2,
                false,
                false,
                true,
                other_seam,
                own_edge_1,
                idx2,
            )?;
        }

        let extract = ExtractOptions {
            uv_curves1: true,
            uv_curves2: true,
            points_3d: true,
        };
        // the point drops of `Homogenize` make the faces' trimmed caches on their
        // B-reps (smsurf_GetSurfaceCache); keep `tangency_partner` live across
        // `extract_geometry_mut` so homogenization (`fix_end_point_class` /
        // `change_edge_point_class_to_near_vertex`) can evaluate the local surface
        // crossing reach at poles.
        let ex = {
            let mut objects = IntersectObjectsMut {
                b: &mut *this_brep,
                other: other_brep.as_deref_mut(),
                side: false,
                curves_3d: &curves_3d,
                uv1: &uv_curves1,
                uv2: &uv_curves2,
                edited: false,
            };
            let ex = cc1.extract_geometry_mut(k, &mut objects, &mut cc2, extract);
            // an edit of the B-reps (not a query) may change what the kept face
            // caches were made from
            if objects.edited {
                for slot in face_caches.iter_mut().flatten() {
                    slot.clear();
                }
                seams = None;
            }
            ex?
        };
        cc1.set_tangency_partner(None);
        cc2.set_tangency_partner(None);
        let found = !ex.curves_3d.is_empty();
        out.curves_3d.extend(ex.curves_3d);
        if let Some(v) = out.this_uv_curves.as_mut() {
            v.extend(ex.uv_curves1.into_iter().map(Some));
        }
        if let Some(v) = out.other_uv_curves.as_mut() {
            v.extend(ex.uv_curves2.into_iter().map(Some));
        }
        if let Some(v) = out.points_3d.as_mut() {
            v.extend(ex.points_3d);
        }
        if found {
            if let Some(v) = out.this_classes.as_mut() {
                v.push(cc1);
            }
            if let Some(v) = out.other_classes.as_mut() {
                v.push(cc2);
            }
        }
    }

    // The classifications refer to these curves by index, so they are returned whenever
    // classifications are requested too (upstream keeps them alive through the
    // classifications; `pOptCC3DCrvs` is then only the caller's cleanup list).
    if options.want_cc_curves || options.want_this_classes || options.want_other_classes {
        out.cc_curves_3d = Some(curves_3d);
        out.cc_this_uv_curves = Some(uv_curves1);
        out.cc_other_uv_curves = Some(uv_curves2);
    }
    Ok(out)
}

/// The axis aligned box of edge `e`'s curve over its interval, grown by the edge's tolerance;
/// `None` when it cannot be computed or holds nothing.
fn edge_box(k: &Kernel, b: &Brep, e: EdgeId) -> Option<Extent3d> {
    let request = crate::nurbs::b_spline_curve::p2::BoundingBoxRequest {
        normal: true,
        pseudo: false,
        polar: false,
    };
    let mut x = crate::query::edge::calculate_bounding_box(k, b, e, request, false)
        .ok()?
        .normal
        .filter(|x| !x.has_negative_volume())?;
    x.expand_absolute(edge::tolerance(b, e).ok()?);
    Some(x)
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use crate::curve::curve::Curve;
    use crate::error::EntityRef;
    use crate::geom::attribute::AttributeStore;
    use crate::geom::context::{Context, NotifyCallback};
    use crate::geom::object::{NotifyOperation, ObjectRef};
    use crate::kernel::Kernel;
    use crate::math::det;
    use crate::primitive::api_curves::{create_arc, create_line_segment};
    use crate::primitive::api_trim_ops::create_planar_faces;
    use crate::topology::edge::NotifyEnv;
    use crate::topology::loopuse::notify_ref;
    use crate::topology::topology::NotifyRecords;
    use std::cell::Cell;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::Arc;

    thread_local! {
        /// Walks over a face's edge uses for its notifications ([`super::notify`]).
        pub(super) static EDGE_USE_WALKS: Cell<u64> = const { Cell::new(0) };
        /// Vertex uses a face's notifications pass the notice to ([`super::notify_loops`]).
        pub(crate) static VERTEX_USE_NOTICES: Cell<u64> = const { Cell::new(0) };
        /// 3D walks of a face loop run ([`super::loop_orientation_3d`]).
        pub(super) static LOOP_WALKS: Cell<u64> = const { Cell::new(0) };
    }

    /// A face loop's 3D walk met again with the same content takes the answer the walk gave
    /// before, without walking: a blend's candidate results, each refused and built again,
    /// carried the same corner patch, walked again at seconds a time. With the memos off (the
    /// check's verify mode) it walks every time, to the same answer.
    #[test]
    fn a_loop_walked_before_is_not_walked_again() {
        let n = 12;
        let point = |i: usize| {
            let t = core::f64::consts::TAU * i as f64 / n as f64;
            crate::math::Vec3::new(30.0 * det::cos(t), 30.0 * det::sin(t), 0.0)
        };
        let curves: Vec<Curve> = (0..n)
            .map(|i| Curve::from(create_line_segment(point(i), point(i + 1)).unwrap()))
            .collect();
        let mut k = Kernel::default();
        let b = create_planar_faces(&mut k, &curves).unwrap();
        let face = b.faces().ids().next().unwrap();
        let outer = b.face(face).unwrap().loops[0];
        let walks = || LOOP_WALKS.with(Cell::get);
        let before = walks();
        let first = super::compute_loop_orientation_3d(&k, &b, face, outer, None).unwrap();
        let second = super::compute_loop_orientation_3d(&k, &b, face, outer, None).unwrap();
        assert_eq!(first, second);
        assert_eq!(walks() - before, 1, "the second is the memo's");
        // A copy of the body, built anew: the same content, the same answer, no walk.
        let copy = create_planar_faces(&mut k, &curves).unwrap();
        let copy_face = copy.faces().ids().next().unwrap();
        let copy_outer = copy.face(copy_face).unwrap().loops[0];
        assert_eq!(
            super::compute_loop_orientation_3d(&k, &copy, copy_face, copy_outer, None).unwrap(),
            first
        );
        assert_eq!(walks() - before, 1);
        // The verify mode walks each time.
        k.memoize_curve_caches = false;
        let off = walks();
        assert_eq!(
            super::compute_loop_orientation_3d(&k, &b, face, outer, None).unwrap(),
            first
        );
        assert_eq!(
            super::compute_loop_orientation_3d(&k, &b, face, outer, None).unwrap(),
            first
        );
        assert_eq!(walks() - off, 2);
    }

    /// #42292: a loop that runs out along its edges and back along the same ones encloses nothing.
    /// It is told apart without a walk, with the answer the walk gives; the face's own loop, and
    /// one that comes back along another edge, are walked.
    #[test]
    fn a_loop_out_and_back_along_the_same_edges_is_not_walked() {
        let n = 12;
        let point = |i: usize| {
            let t = core::f64::consts::TAU * i as f64 / n as f64;
            crate::math::Vec3::new(30.0 * det::cos(t), 30.0 * det::sin(t), 0.0)
        };
        let curves: Vec<Curve> = (0..n)
            .map(|i| Curve::from(create_line_segment(point(i), point(i + 1)).unwrap()))
            .collect();
        let mut k = Kernel::default();
        let b = create_planar_faces(&mut k, &curves).unwrap();
        let face = b.faces().ids().next().unwrap();
        let outer = b.face(face).unwrap().loops[0];
        let (lu, _) = super::lu1::loop_loopuses(&b, outer).unwrap();
        let out = super::lu1::edgeuses(&b, lu, None, None).unwrap();
        // the use of the same edge that runs the other way
        let back = |eu| {
            let edge = super::eu1::edge(&b, eu).unwrap().unwrap();
            let sense = super::eu1::orientation(&b, eu).unwrap();
            let uses = &b.edge(edge).unwrap().edgeuses;
            *uses
                .iter()
                .find(|&&other| super::eu1::orientation(&b, other).unwrap() != sense)
                .unwrap()
        };
        let walks = || LOOP_WALKS.with(Cell::get);

        let slit = [out[0], out[1], back(out[1]), back(out[0])];
        let before = walks();
        let told = super::loop_orientation_3d(&k, &b, face, &slit, None).unwrap();
        assert_eq!(told, super::OrientType::Unknown);
        assert_eq!(walks(), before, "no walk");
        let walked = super::loop_orientation_walk(&k, &b, face, &slit, None).unwrap();
        assert_eq!(walked, told);

        for other in [&out[..], &[out[0], out[1], back(out[1]), back(out[2])][..]] {
            assert!(!super::loop_is_a_slit(&k, &b, face, other).unwrap());
        }
        assert_ne!(
            super::loop_orientation_3d(&k, &b, face, &out, None).unwrap(),
            super::OrientType::Unknown
        );
        assert_eq!(walks(), before + 1);
    }

    /// The B-rep's tolerance is in the walk's key: it sets the floor of the planar shortcut
    /// inside the walk, so a loop of arcs on a plane that the shortcut settles at one B-rep
    /// tolerance and hands to the sampled walk at another is walked again under the other, not
    /// given the first's kept answer.
    #[test]
    fn a_loop_under_another_brep_tolerance_is_walked_again() {
        let half = |from: f64, to: f64| {
            Curve::from(create_arc(crate::math::Point3::ZERO, 30.0, from, to).unwrap())
        };
        let curves = [half(0.0, 180.0), half(180.0, 360.0)];
        let mut k = Kernel::default();
        let mut b = create_planar_faces(&mut k, &curves).unwrap();
        let face = b.faces().ids().next().unwrap();
        let outer = b.face(face).unwrap().loops[0];
        let (lu, _) = super::lu1::loop_loopuses(&b, outer).unwrap();
        let edgeuses = super::lu1::edgeuses(&b, lu, None, None).unwrap();
        let fine = b.tolerance();
        // a floor (2 tol L, L about 190 mm) well past the disc's area (about 2,830 mm²)
        let coarse = 100.0;
        assert!(super::planar_loop_orientation(&k, &b, face, &edgeuses)
            .unwrap()
            .is_some());
        let fine_key = super::loop_walk_key(&k, &b, face, &edgeuses).unwrap();
        b.set_tolerance(coarse);
        assert!(super::planar_loop_orientation(&k, &b, face, &edgeuses)
            .unwrap()
            .is_none());
        assert_ne!(
            super::loop_walk_key(&k, &b, face, &edgeuses).unwrap(),
            fine_key
        );
        b.set_tolerance(fine);
        let walks = || LOOP_WALKS.with(Cell::get);
        let before = walks();
        let at_fine = super::compute_loop_orientation_3d(&k, &b, face, outer, None).unwrap();
        assert_eq!(walks() - before, 1);
        b.set_tolerance(coarse);
        let at_coarse = super::compute_loop_orientation_3d(&k, &b, face, outer, None).unwrap();
        assert_eq!(walks() - before, 2, "not the fine tolerance's kept answer");
        assert_eq!(at_coarse, at_fine);
        // each tolerance's answer is kept under its own key
        b.set_tolerance(fine);
        assert_eq!(
            super::compute_loop_orientation_3d(&k, &b, face, outer, None).unwrap(),
            at_fine
        );
        assert_eq!(walks() - before, 2);
    }

    /// The 3D walk of a loop through a singular point of its surface, the apex of a cone
    /// sector: asked
    /// again, it is the memo's answer, without walking; the verify mode walks again, to the
    /// same answer. (The primitive's UV trims join up at the apex, so
    /// [`super::compute_loop_orientation`] takes the UV path there; the walk is asked for
    /// directly, as the check's 3D request does.)
    #[test]
    fn a_loop_through_a_cone_apex_is_walked_once() {
        let mut k = Kernel::default();
        // a quarter of the cone: the walk of a whole cone's loop ends on another periodic
        // copy of its start, which is Unknown
        let b = crate::primitive::api_primitives::create_partial_cone(
            &mut k,
            crate::math::Point3::ZERO,
            20.0,
            0.0,
            30.0,
            0.0,
            90.0,
        )
        .unwrap();
        let face = b
            .faces()
            .ids()
            .find(|&f| {
                b.face(f)
                    .ok()
                    .and_then(|fc| fc.surface.as_ref())
                    .is_some_and(|s| {
                        matches!(s.kind(), crate::surface::surface::SurfaceKind::Cone(_))
                    })
            })
            .unwrap();
        let apex_loop = b.face(face).unwrap().loops[0];
        let walks = || LOOP_WALKS.with(Cell::get);
        let before = walks();
        let first = super::compute_loop_orientation_3d(&k, &b, face, apex_loop, None).unwrap();
        assert_ne!(first, super::OrientType::Unknown);
        assert_eq!(walks() - before, 1);
        assert_eq!(
            super::compute_loop_orientation_3d(&k, &b, face, apex_loop, None).unwrap(),
            first
        );
        assert_eq!(walks() - before, 1, "the second is the memo's");
        k.memoize_curve_caches = false;
        assert_eq!(
            super::compute_loop_orientation_3d(&k, &b, face, apex_loop, None).unwrap(),
            first
        );
        assert_eq!(walks() - before, 2, "the verify mode walks");
    }

    #[derive(Debug)]
    struct Listener(Arc<AtomicU64>);
    impl NotifyCallback for Listener {
        fn execute(
            &mut self,
            _: NotifyOperation,
            _: ObjectRef,
            _: Option<ObjectRef>,
            _: Option<ObjectRef>,
            _: Option<ObjectRef>,
        ) -> crate::Result<()> {
            self.0.fetch_add(1, Ordering::Relaxed);
            Ok(())
        }
    }

    /// A face's edit notification walks the face's edge uses only for someone to hear
    /// it (#14329). An edge use's `PostEdit` changes nothing of it and no record or
    /// attribute; only a notify callback sees it. Each edge added to a face notifies the
    /// face, so building the cap of an outline of N lines walked O(N²) edge uses. Other
    /// operations, which clear the edge uses' UV trims and gaps, still walk them.
    #[test]
    fn an_unheard_face_edit_does_not_walk_the_edge_uses() {
        let n = 24;
        let point = |i: usize| {
            let t = core::f64::consts::TAU * i as f64 / n as f64;
            crate::math::Vec3::new(30.0 * det::cos(t), 30.0 * det::sin(t), 0.0)
        };
        let curves: Vec<Curve> = (0..n)
            .map(|i| Curve::from(create_line_segment(point(i), point(i + 1)).unwrap()))
            .collect();
        let mut k = Kernel::default();
        let mut b = create_planar_faces(&mut k, &curves).unwrap();
        let face = b.faces().ids().next().unwrap();
        let key_of = |e: EntityRef| notify_ref(e);
        let heard = Arc::new(AtomicU64::new(0));
        let mut notify = |operation, context: Option<&mut Context>| {
            let mut records = NotifyRecords::new();
            let mut attributes = AttributeStore::default();
            let mut env = NotifyEnv {
                records: &mut records,
                attributes: &mut attributes,
                context,
                key_of: &key_of,
            };
            EDGE_USE_WALKS.with(|w| w.set(0));
            super::notify(&mut b, face, &mut env, None, operation, [None; 3]).unwrap();
            EDGE_USE_WALKS.with(Cell::get)
        };
        let mut quiet = Context::default();
        let mut listened = Context::default();
        listened.set_user_notify_callback(Some(Box::new(Listener(heard.clone()))));
        assert_eq!(notify(NotifyOperation::PostEdit, None), 0);
        assert_eq!(notify(NotifyOperation::PostEdit, Some(&mut quiet)), 0);
        assert_eq!(notify(NotifyOperation::PostEdit, Some(&mut listened)), 1);
        // the face, each of its edge uses and each of its vertex uses
        assert!(heard.load(Ordering::Relaxed) > 2 * n as u64);
        assert_eq!(notify(NotifyOperation::ChangeGeometry, Some(&mut quiet)), 1);
    }

    /// A loop taken off a face and put back passes the edit's notice to its own vertex
    /// uses only, however many loops the face holds (#12063). Each move passed it to
    /// every vertex use of both faces: a cut that moves every hole of a face with N holes
    /// onto the new face visited O(N²) vertex uses.
    #[test]
    fn a_moved_loop_notifies_its_own_vertex_uses_only() {
        let notices = |n: usize| {
            let line = |a: (f64, f64), b: (f64, f64)| {
                Curve::from(
                    create_line_segment(
                        crate::math::Vec3::new(a.0, a.1, 0.0),
                        crate::math::Vec3::new(b.0, b.1, 0.0),
                    )
                    .unwrap(),
                )
            };
            let square = |x: f64, y: f64, w: f64| {
                let c = [(x, y), (x + w, y), (x + w, y + w), (x, y + w), (x, y)];
                c.windows(2).map(|s| line(s[0], s[1])).collect::<Vec<_>>()
            };
            let w = 10.0 * (n + 1) as f64;
            let mut curves = square(0.0, 0.0, w);
            for i in 0..n {
                curves.extend(square(10.0 * (i + 1) as f64 - 2.0, w / 2.0 - 2.0, 4.0));
            }
            let mut k = Kernel::default();
            let mut b = create_planar_faces(&mut k, &curves).unwrap();
            let face = b.faces().ids().next().unwrap();
            let loops = crate::topology::face::p2::loops(&b, face, false, None).unwrap();
            assert_eq!(loops.len(), n + 1);
            let hole = loops[n];
            VERTEX_USE_NOTICES.with(|v| v.set(0));
            crate::topology::face::p1::remove_loop(&mut b, face, hole).unwrap();
            crate::topology::face::p1::insert_loop(&mut b, face, hole).unwrap();
            VERTEX_USE_NOTICES.with(Cell::get)
        };
        // the hole's four corners, once, as it goes back on
        assert_eq!([2, 16].map(notices), [4, 4]);
    }

    #[test]
    fn certified_low_degree_orientation_handles_rational_quadratics_and_fallbacks() {
        use super::{certified_low_degree_orientation, uv_loop_orientation_refs, OrientType};
        use crate::nurbs::b_spline_curve::BSplineCurve;
        use crate::nurbs::crv_basic::Curve as RawNurbs;
        use crate::nurbs::math::{CPoint, NOZ};

        let make_curve = |deg: usize, knots: Vec<f64>, cpts: Vec<CPoint>| -> Curve {
            let mut bs = BSplineCurve::new(2);
            bs.nurb = Some(RawNurbs::new(cpts, deg, knots).unwrap());
            Curve::from(bs)
        };
        let hp = |x: f64, y: f64, w: f64| CPoint::new(x * w, y * w, NOZ, w);

        // 1. Standard 4-span rational quadratic circle (radius 3, centered at (5, -2)):
        let w = std::f64::consts::FRAC_1_SQRT_2;
        let (cx, cy, r) = (5.0, -2.0, 3.0);
        let circle = make_curve(
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 3.0, 3.0, 4.0, 4.0, 4.0],
            vec![
                hp(cx + r, cy, 1.0),
                hp(cx + r, cy + r, w),
                hp(cx, cy + r, 1.0),
                hp(cx - r, cy + r, w),
                hp(cx - r, cy, 1.0),
                hp(cx - r, cy - r, w),
                hp(cx, cy - r, 1.0),
                hp(cx + r, cy - r, w),
                hp(cx + r, cy, 1.0),
            ],
        );
        let k = Kernel::default();
        assert_eq!(
            certified_low_degree_orientation(&[&circle], &[true]),
            Some(OrientType::Same)
        );
        assert_eq!(
            certified_low_degree_orientation(&[&circle], &[false]),
            Some(OrientType::Opposite)
        );
        assert_eq!(
            uv_loop_orientation_refs(&k, &[&circle], &[true]).unwrap(),
            OrientType::Same
        );
        assert_eq!(
            uv_loop_orientation_refs(&k, &[&circle], &[false]).unwrap(),
            OrientType::Opposite
        );

        // 2. Mixed degree-1 line segments + concave degree-2 arc inside a CCW rectangle.
        let line = |a: (f64, f64), b: (f64, f64)| {
            make_curve(
                1,
                vec![0.0, 0.0, 1.0, 1.0],
                vec![
                    CPoint::new(a.0, a.1, NOZ, 1.0),
                    CPoint::new(b.0, b.1, NOZ, 1.0),
                ],
            )
        };
        let concave_arc = make_curve(
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            vec![hp(4.0, 0.0, 1.0), hp(3.5, 2.0, 0.8), hp(4.0, 4.0, 1.0)],
        );
        let bot = line((0.0, 0.0), (4.0, 0.0));
        let top = line((4.0, 4.0), (0.0, 4.0));
        let left = line((0.0, 4.0), (0.0, 0.0));
        assert_eq!(
            certified_low_degree_orientation(
                &[&bot, &concave_arc, &top, &left],
                &[true, true, true, true]
            ),
            Some(OrientType::Same)
        );
        assert_eq!(
            certified_low_degree_orientation(
                &[&left, &top, &concave_arc, &bot],
                &[false, false, false, false]
            ),
            Some(OrientType::Opposite)
        );

        // 3. Thin crescent whose lobe-bound enclosure straddles 0 -> returns None and
        //    falls back cleanly to exact `loop_area_sign`.
        let outer_arc = make_curve(
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            vec![hp(0.0, 0.0, 1.0), hp(1.0, 2.0, 1.0), hp(2.0, 0.0, 1.0)],
        );
        let inner_arc = make_curve(
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            vec![hp(2.0, 0.0, 1.0), hp(1.0, 1.8, 1.0), hp(0.0, 0.0, 1.0)],
        );
        assert_eq!(
            certified_low_degree_orientation(&[&outer_arc, &inner_arc], &[true, true]),
            None
        );
        assert_eq!(
            uv_loop_orientation_refs(&k, &[&outer_arc, &inner_arc], &[true, true]).unwrap(),
            OrientType::Opposite
        );

        // 4. Non-positive weight -> must reject and fall back (never falsely certify).
        let bad_weight = make_curve(
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            vec![
                CPoint::new(0.0, 0.0, NOZ, 1.0),
                CPoint::new(1.0, 1.0, NOZ, -0.5),
                CPoint::new(2.0, 0.0, NOZ, 1.0),
            ],
        );
        assert_eq!(
            certified_low_degree_orientation(&[&bad_weight], &[true]),
            None
        );

        // 5. Non-multiplicity-2 interior knot (C1 quadratic B-spline, not piecewise Bezier)
        //    -> must reject and fall back.
        let c1_quad = make_curve(
            2,
            vec![0.0, 0.0, 0.0, 0.5, 1.0, 1.0, 1.0],
            vec![
                hp(0.0, 0.0, 1.0),
                hp(1.0, 0.0, 1.0),
                hp(1.0, 1.0, 1.0),
                hp(0.0, 0.0, 1.0),
            ],
        );
        assert_eq!(certified_low_degree_orientation(&[&c1_quad], &[true]), None);

        // 6. Mixed NOW and explicit finite weight -> must reject so `euclid_ivl` stays
        //    consistent with `nurb.is_rational()`.
        let mixed_weight = make_curve(
            2,
            vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            vec![
                CPoint::new(0.0, 0.0, NOZ, crate::nurbs::math::NOW),
                CPoint::new(1.0, 1.0, NOZ, 1.0),
                CPoint::new(2.0, 0.0, NOZ, crate::nurbs::math::NOW),
            ],
        );
        assert_eq!(
            certified_low_degree_orientation(&[&mixed_weight], &[true]),
            None
        );
    }

    #[test]
    fn compute_loop_orientation_rejects_cached_trim_with_drop_failed_status() {
        use super::{
            compute_loop_orientation, create_uv_trim_curves, face2, lu1, OrientType, Point3,
        };
        use crate::nurbs::b_spline_curve::BSplineCurve;
        use crate::nurbs::crv_basic::Curve as RawNurbs;
        use crate::nurbs::math::{CPoint, NOW, NOZ};
        use crate::primitive::api_curves::create_line_segment;
        use crate::primitive::api_trim_ops::create_planar_faces;
        use crate::surface::surface::p2::DropCurveFail;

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
        let l = face2::loops(&b, f, false, None).unwrap()[0];
        create_uv_trim_curves(&k, &mut b, f, false, None).unwrap();

        // Replace every cached UV trim with a reversed (CW) 2D line segment so the UV path
        // would return Opposite, while the 3D loop is CCW (Same). Then attach a DropFailed
        // record to the first edgeuse: compute_loop_orientation must check
        // existing_uv_trim_curve's status, reject the failed cached trim, and fall back to
        // the 3D walk (Same).
        let (lu1, _) = lu1::loop_loopuses(&b, l).unwrap();
        let eus = lu1::edgeuses(&b, lu1, None, None).unwrap();
        let rev_uv = [
            (0.0, 0.0),
            (0.0, 10.0),
            (10.0, 10.0),
            (10.0, 0.0),
            (0.0, 0.0),
        ];
        for (&eu, w) in eus.iter().zip(rev_uv.windows(2)) {
            let mut bs = BSplineCurve::new(2);
            bs.nurb = Some(
                RawNurbs::new(
                    vec![
                        CPoint::new(w[0].0, w[0].1, NOZ, NOW),
                        CPoint::new(w[1].0, w[1].1, NOZ, NOW),
                    ],
                    1,
                    vec![0.0, 0.0, 1.0, 1.0],
                )
                .unwrap(),
            );
            b.edgeuse_mut(eu).unwrap().uv_trim_curve = Some(Curve::from(bs));
            b.edgeuse_mut(eu).unwrap().orientation = OrientType::Same;
        }
        // Without drop_curve_fail, the reversed UV trims produce Opposite.
        let mut b_ok = b.clone_standing_for_self().unwrap();
        assert_eq!(
            compute_loop_orientation(&k, &mut b_ok, f, l, None, false).unwrap(),
            OrientType::Opposite
        );

        // With drop_curve_fail present alongside the cached trim, status is DropFailed so
        // compute_loop_orientation must reject the UV path and match the 3D walk.
        b.edgeuse_mut(eus[0]).unwrap().drop_curve_fail = Some(Box::new(DropCurveFail::default()));
        let mut b_3d = b.clone_standing_for_self().unwrap();
        let orient_3d = compute_loop_orientation(&k, &mut b_3d, f, l, None, true).unwrap();
        let orient_default = compute_loop_orientation(&k, &mut b, f, l, None, false).unwrap();
        assert_eq!(orient_default, orient_3d);
        assert_eq!(orient_default, OrientType::Same);
    }

    #[test]
    fn make_vertex_loop_and_unheard_notify_loops_are_local_reset_gaps_and_notify_listeners() {
        let make_plate = |n: usize| {
            let line = |a: (f64, f64), b: (f64, f64)| {
                Curve::from(
                    create_line_segment(
                        crate::math::Vec3::new(a.0, a.1, 0.0),
                        crate::math::Vec3::new(b.0, b.1, 0.0),
                    )
                    .unwrap(),
                )
            };
            let square = |x: f64, y: f64, w: f64| {
                let c = [(x, y), (x + w, y), (x + w, y + w), (x, y + w), (x, y)];
                c.windows(2).map(|s| line(s[0], s[1])).collect::<Vec<_>>()
            };
            let w = 10.0 * (n + 1) as f64;
            let mut curves = square(0.0, 0.0, w);
            for i in 0..n {
                curves.extend(square(10.0 * (i + 1) as f64 - 2.0, w / 2.0 - 2.0, 4.0));
            }
            let mut k = Kernel::default();
            let b = create_planar_faces(&mut k, &curves).unwrap();
            let face = b.faces().ids().next().unwrap();
            (b, face)
        };

        // 1. Unheard `make_vertex_loop` notifies only the new loop's single vertexuse,
        //    independent of how many existing loops the face already holds.
        let unheard_notices = |n: usize| {
            let (mut b, face) = make_plate(n);
            let key_of = |e: EntityRef| notify_ref(e);
            let mut records = NotifyRecords::new();
            let mut attributes = AttributeStore::default();
            let mut quiet = Context::default();
            let mut env = NotifyEnv {
                records: &mut records,
                attributes: &mut attributes,
                context: Some(&mut quiet),
                key_of: &key_of,
            };
            EDGE_USE_WALKS.with(|w| w.set(0));
            VERTEX_USE_NOTICES.with(|v| v.set(0));
            crate::topology::brep::p9::make_vertex_loop(
                &mut b,
                face,
                crate::math::Point3::new(1.0, 1.0, 0.0),
                super::OrientType::Same,
                &mut env,
            )
            .unwrap();
            assert_eq!(EDGE_USE_WALKS.with(Cell::get), 0);
            VERTEX_USE_NOTICES.with(Cell::get)
        };
        assert_eq!([2, 16].map(unheard_notices), [1, 1]);

        // 2. When a listener is installed, `make_vertex_loop` keeps full face notification.
        let (mut b, face) = make_plate(6);
        let key_of = |e: EntityRef| notify_ref(e);
        let heard = Arc::new(AtomicU64::new(0));
        let mut records = NotifyRecords::new();
        let mut attributes = AttributeStore::default();
        let mut listened = Context::default();
        listened.set_user_notify_callback(Some(Box::new(Listener(heard.clone()))));
        let mut env = NotifyEnv {
            records: &mut records,
            attributes: &mut attributes,
            context: Some(&mut listened),
            key_of: &key_of,
        };
        EDGE_USE_WALKS.with(|w| w.set(0));
        VERTEX_USE_NOTICES.with(|v| v.set(0));
        crate::topology::brep::p9::make_vertex_loop(
            &mut b,
            face,
            crate::math::Point3::new(1.0, 1.0, 0.0),
            super::OrientType::Same,
            &mut env,
        )
        .unwrap();
        assert_eq!(EDGE_USE_WALKS.with(Cell::get), 1);
        // 1 outer loop (4 vus) + 6 holes (24 vus) + 1 new vertex loop (1 vu) = 29 vertex uses.
        assert_eq!(VERTEX_USE_NOTICES.with(Cell::get), 29);
        assert!(heard.load(Ordering::Relaxed) > 29);

        // 3. Unheard `notify_loops(PostEdit)` resets initialized gaps on selected loops only,
        //    then resets all loops when `loops == None`, and preserves dangling NotFound errors.
        let (mut b, face) = make_plate(2);
        let loops = crate::topology::face::p2::loops(&b, face, false, None).unwrap();
        let vus_a = super::upward_vertexuses(&b, face, Some(&[loops[1]])).unwrap();
        let vus_b = super::upward_vertexuses(&b, face, Some(&[loops[2]])).unwrap();
        for &vu in vus_a.iter().chain(vus_b.iter()) {
            let r = b.vertexuse_mut(vu).unwrap();
            r.vertex_edge_gap.vertexuse = Some(vu);
            r.vertex_edge_gap.gap_3d = 0.25;
            r.vertex_face_gap.vertexuse = Some(vu);
            r.vertex_face_gap.gap_3d = 0.5;
            assert!(r.vertex_edge_gap.is_init());
            assert!(r.vertex_face_gap.is_init());
        }
        let mut records = NotifyRecords::new();
        let mut attributes = AttributeStore::default();
        let mut env = NotifyEnv {
            records: &mut records,
            attributes: &mut attributes,
            context: None,
            key_of: &key_of,
        };
        super::notify_loops(
            &mut b,
            face,
            &mut env,
            None,
            NotifyOperation::PostEdit,
            [None; 3],
            Some(&[loops[1]]),
        )
        .unwrap();
        for &vu in &vus_a {
            let r = b.vertexuse(vu).unwrap();
            assert!(!r.vertex_edge_gap.is_init());
            assert!(!r.vertex_face_gap.is_init());
        }
        for &vu in &vus_b {
            let r = b.vertexuse(vu).unwrap();
            assert!(r.vertex_edge_gap.is_init());
            assert!(r.vertex_face_gap.is_init());
        }
        super::notify_loops(
            &mut b,
            face,
            &mut env,
            None,
            NotifyOperation::PostEdit,
            [None; 3],
            None,
        )
        .unwrap();
        for &vu in &vus_b {
            let r = b.vertexuse(vu).unwrap();
            assert!(!r.vertex_edge_gap.is_init());
            assert!(!r.vertex_face_gap.is_init());
        }

        // Dangling vertexuse referenced by an edgeuse still surfaces NotFound.
        let eus = super::upward_edgeuses(&b, face, Some(&[loops[1]])).unwrap();
        b.edgeuse_mut(eus[0]).unwrap().vertexuse =
            Some(crate::topology::VertexuseId::from_index(99_999));
        let err = super::notify_loops(
            &mut b,
            face,
            &mut env,
            None,
            NotifyOperation::PostEdit,
            [None; 3],
            Some(&[loops[1]]),
        )
        .unwrap_err();
        assert!(matches!(err, crate::error::SolidError::NotFound { .. }));

        // 4. MetadataRelay and open_candidate (`pending_notifications`) both count as active
        //    observers even when local user/sys notify callbacks are `None`.
        let (mut b_relay, face_relay) = make_plate(4);
        let mut k = Kernel::default();
        let work = crate::geom::context::ProofWork::new(64_000);
        let relay = crate::geom::context::MetadataRelay::new(work.clone()).unwrap();
        EDGE_USE_WALKS.with(|w| w.set(0));
        VERTEX_USE_NOTICES.with(|v| v.set(0));
        Context::with_metadata_relay(&mut k, Some(relay.clone()), |k| {
            assert!(k.context.user_notify_callback().is_none());
            assert!(k.context.sys_notify_callback().is_none());
            let mut records = NotifyRecords::new();
            let mut attributes = AttributeStore::default();
            let mut env = NotifyEnv {
                records: &mut records,
                attributes: &mut attributes,
                context: Some(&mut k.context),
                key_of: &key_of,
            };
            crate::topology::brep::p9::make_vertex_loop(
                &mut b_relay,
                face_relay,
                crate::math::Point3::new(1.0, 1.0, 0.0),
                super::OrientType::Same,
                &mut env,
            )?;
            Ok(())
        })
        .unwrap();
        assert_eq!(EDGE_USE_WALKS.with(Cell::get), 1);
        // 1 outer loop (4 vus) + 4 holes (16 vus) + 1 new vertex loop (1 vu) = 21 vertex uses.
        assert_eq!(VERTEX_USE_NOTICES.with(Cell::get), 21);
        let relayed = Arc::new(AtomicU64::new(0));
        let mut dest = Context::default();
        dest.set_proof_work(Some(work));
        dest.set_user_notify_callback(Some(Box::new(Listener(relayed.clone()))));
        relay.drain_into(&mut dest);
        assert!(relayed.load(Ordering::Relaxed) > 21);

        // Candidate scope (`open_candidate`) buffers notifications before a callback is bound.
        let (mut b_cand, face_cand) = make_plate(2);
        let mut pending_ctx = Context::default();
        let scope = pending_ctx.open_candidate();
        EDGE_USE_WALKS.with(|w| w.set(0));
        VERTEX_USE_NOTICES.with(|v| v.set(0));
        {
            let mut records = NotifyRecords::new();
            let mut attributes = AttributeStore::default();
            let mut env = NotifyEnv {
                records: &mut records,
                attributes: &mut attributes,
                context: Some(&mut pending_ctx),
                key_of: &key_of,
            };
            super::notify_loops(
                &mut b_cand,
                face_cand,
                &mut env,
                None,
                NotifyOperation::PostEdit,
                [None; 3],
                None,
            )
            .unwrap();
        }
        assert_eq!(EDGE_USE_WALKS.with(Cell::get), 1);
        assert_eq!(VERTEX_USE_NOTICES.with(Cell::get), 12);
        let deferred = Arc::new(AtomicU64::new(0));
        pending_ctx.set_user_notify_callback(Some(Box::new(Listener(deferred.clone()))));
        pending_ctx.close_candidate(scope, true);
        assert!(deferred.load(Ordering::Relaxed) > 12);
    }
}
