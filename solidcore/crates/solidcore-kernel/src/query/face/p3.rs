//! `SmFace` queries, part 3: the tight bounding box of a face
//! (`SmFace::CalculateTightBoundingBox`), the classification of a UV line against a face
//! (`sm_FaceClassifyUVLine`), the loop bisector `SmFace::ClassifyLoops` classifies a
//! loop with (`sms_FindAndClassifyLoopBisector`), and the sector classification of a
//! curve crossing the face boundary at an edge or vertex
//! (`SmFace::SectorClassifyCurveOn`).
//!
//! Upstream: `source/SMLib/src/SmFace.cpp`, `source/SMLib/inc/SmFace.h`,
//! `source/SMLib/inc/SmCurveClass.h` (`SmClassifyProblem`).
//!
//! | Rust                                          | Upstream                                    |
//! |-----------------------------------------------|---------------------------------------------|
//! | [`calculate_tight_bounding_box`], [`calculate_tight_bounding_box_into`] | `SmFace::CalculateTightBoundingBox` |
//! | `face_directed_max` (WR-588), `cell_directed_max`, `cell_rises`, `cell_division` (WR-651) | `sm_FaceDirectedMax`, `sm_CellDirectedMax`, `sm_CellMonotone` (the fork tangency-labs/smlib@9d44c1b), `sm_CellDivision` (tangency-labs/smlib@326de73) |
//! | [`face_classify_uv_line`]                     | `sm_FaceClassifyUVLine` (file static)       |
//! | [`face_classify_uv_line_mut`]                 | `sm_FaceClassifyUVLine` (in place)          |
//! | [`find_and_classify_loop_bisector`], [`LoopBisector`] | `sms_FindAndClassifyLoopBisector`   |
//! | [`sector_classify_curve_on`], [`SectorEdgeuse`], [`SectorClassifyInput`], [`SectorClass`] | `SmFace::SectorClassifyCurveOn` |
//! | [`ClassifyProblem`] (re-export of [`crate::query::face::p1::ClassifyProblem`]) | `SmClassifyProblem` (`SmCurveClass.h`) |
//! | [`ClassifyCurveObjects`], [`LoopObjectCurves`] | the curves `ReSet` stores in an `SmCurveClassification` |
//! | `surface_is_planar`, `surface_bounding_box` (private) | `SmSurface::IsPlanar`, `SmSurface::CalculateBoundingBox` of the face's surface |
//! | `find_element_in_masked_array` (private)      | `SmTArray::FindElementInMaskedArray`        |
//! | [`check_face_coordinates`]                    | none (HANG-29 guard)                        |
//!
//! Deviations:
//! - **Coordinate bound (HANG-29).** [`calculate_tight_bounding_box`] and the face
//!   point and edge-curve classifications of `query::face::p1` first refuse a face whose
//!   vertices, loose edge boxes or loose surface box reach a coordinate above `1e150`
//!   ([`check_face_coordinates`]); upstream does not return on such a face.
//! - **Object model.** The face is a record of a [`Brep`]; the functions take the B-rep
//!   and the face's id. Statuses are results: `SM_SUCCESS` is `Ok`, `SER` / `NER`
//!   returns propagate as errors, `AERN_MSG(.., SM_ERR_INVALID_INPUT, ..)` is
//!   [`SolidError::InvalidInput`] (the bisector's `SM_ERR_METHOD_FAILURE_QUITING`
//!   check is unreachable: a failed drop skips the edge use first). Null pointers upstream dereferences (an edge use without
//!   edge, an edge without curve, a face without surface, a loop without loop use, a
//!   missing mate or vertex use) are [`SolidError::InvalidInput`].
//! - **Classification handles.** The curves a classification classifies are handles
//!   of the caller's choosing ([`CurveOnClassifyObjects`]); the curves these functions
//!   make (the UV line of [`face_classify_uv_line`], the curve on surface and UV trim
//!   line of [`find_and_classify_loop_bisector`]) are handed to the caller's
//!   [`ClassifyCurveObjects`], which returns their handles and resolves them (upstream:
//!   pointers the classification or the caller deletes; the `SmObjDelete` cleanups and
//!   `ReplaceObj` are the replacement of the stored curves). [`LoopObjectCurves`]
//!   borrows the B-rep and resolves the face, surface, topology, edge curve and trim
//!   curve handles `CurveOnClassify` makes against it.
//! - **B-rep snapshots.** `PointClassify` (tight box) and `SmEdge::IsSeam` (bisector)
//!   may attach missing UV trim curves to the B-rep, and `SetUVTrimCurve` then raises
//!   the edge (and vertex) tolerances, which changes later tolerance-expanded boxes.
//!   The tight box takes a [`LazyBrep`]: given `&mut Brep` the edits persist, as
//!   upstream; given `&Brep` they go to a private copy and are lost. The bisector's
//!   `IsSeam` and classifications share one snapshot of the B-rep (a
//!   `CurveOnClassifyCache`, shared by every loop of `SmFace::ClassifyLoops`): the
//!   healer copies its UV trims, tolerance growth and gap caches back to its B-rep, as
//!   upstream's stay on the face's own B-rep; the public entry points discard it.
//! - **Surface boxes of a face's surface.** `IsPlanar` and `CalculateBoundingBox` of a
//!   B-spline, plane or surface of revolution expand their boxes by the owning face's
//!   tolerance (`GetFace()->GetTolerance()`); the port's surface cannot reach its face,
//!   so `calculate_tight_bounding_box` computes the unexpanded boxes and expands them
//!   by the face's tolerance itself (the expansion is the last step upstream).
//! - **Ignored statuses.** Where upstream ignores a status (`GlobalPointSolve` and
//!   `PointClassify` in the tight box, `EuclidianStepOff`, `CurveOnClassify` in the
//!   bisector, `SetMinMax`) the port ignores the error, except
//!   [`SolidError::Unported`], which propagates. A failed `GlobalPointSolve` gives no
//!   solutions; a failed `EuclidianStepOff` leaves its start parameter, unclamped (its
//!   outputs as upstream initialises them); a failed surface evaluation in the tight
//!   box adds the partially evaluated point, as `SmSurfaceEval::Pos` returns it. The
//!   fork's `sm_CellDirectedMax` (WR-588) propagates the solve's and the classification's
//!   errors where upstream's tight box ignores them; the port's search ignores them as
//!   upstream's tight box does, so the two differ only where those calls fail outright. A failed solve
//!   in the trimmed-face search gives a cell with no solution, which counts with its loose
//!   box, so the box only grows (safer than the fork's SER, which would fail the box).
//! - **A hole's outside is the face.** `SectorClassifyCurveOn`'s loop-containment retry
//!   takes a stepped-off point that an inner loop measured clockwise
//!   ([`compute_loop_orientation`](crate::topology::face::p3::compute_loop_orientation))
//!   does not wind around for inside the face when the face's outer loop winds it
//!   counter-clockwise and none of its inner loops winds it, each loop reading the point
//!   in its own period of a closed surface (`holds_point_beside_hole`). Upstream reads
//!   every point its loop does not wind around as outside, so a curve leaving a vertex
//!   of a hole into the face, tangent to the hole's boundary there, was classified out
//!   of the face. Every other reading keeps upstream's: outside.
//! - **Same curve on two edges.** `SectorClassifyCurveOn` compares the curve pointers
//!   of two different edges; an edge owns its curve in the port, so two edges never
//!   share one (`bSingleCurveOnEdges` is always false), as in `query::edge`.
//! - **Secants within tolerance.** `SectorClassifyCurveOn` ends a single edge's sectoring
//!   once no angle between the curve's and the edge's tangents is below 2°. After the
//!   first round those tangents are secants to the stepped-off points, and the port
//!   accepts them only once the points are more than the intersection tolerance apart: a
//!   curve a hair inside a tangent edge turns its secant past 2° at a step of a tolerance
//!   while still within tolerance of the edge, and upstream reads it inside a face it only
//!   touches.
//! - **A containment reading within tolerance.** `SectorClassifyCurveOn`'s loop-containment
//!   retry trusts the side of a stepped-off point only when the point is more than the
//!   intersection tolerance off both of the sector's edges, as the secants above, and steps on
//!   otherwise; a curve that never parts from them so far keeps its farthest reading and its
//!   possible problem. Upstream passes `ContainsUVPoint` that tolerance, which ignores it and
//!   reads a point on an edge only within the edge's own: a curve that leaves the vertex along
//!   an edge to a high order, and that lies on its surfaces only to its own larger tolerance (a
//!   curvature round's end rib), was classified by the side its fit's error took (#21178).
//! - **Nested circles that touch at a vertex.** `SectorClassifyCurveOn` reads the secants of the
//!   second edge use and of the curve from the first edge use's end at the vertex. Where either
//!   one's circle and the first edge use's lie one inside the other and touch by the contact rule
//!   (two such circles in one plane that overlap past touching by up to the contact tolerance
//!   touch at one point, as the boolean reads them), its ends lie up to that tolerance off the
//!   other's, and its secants are read from its own end. From the other end the offset leans a
//!   secant to the side of the overlap, against the touch, and two nested circles part so slowly
//!   that the steps never see past it. Circles touching from outside part fast and keep upstream's
//!   reading.
//! - **The turn round a sliver's tip (#10564).** `SectorClassifyCurveOn` reads a sector whose
//!   bounding tangents lie under 1e-3 rad apart as too small to hold the curve. Upstream takes
//!   the unsigned angle between them, so the sector that is all the turn but a sliver (the
//!   material round the tip of a sketch's sliver notch) was read as the sliver, outside from
//!   every direction. The port keeps upstream's reading unless EU2's tangent leans decisively
//!   away from EU1's binormal (measured against the binormal's part square to EU1's tangent,
//!   past the rounding floor and half the angle's sine): collinear tangents, rounding noise and
//!   tangents that leave the plane keep it.
//! - **`SmCrvOnSurf`** preserves a face surface's concrete dispatch.
//! - **`FindElementInMaskedArray` (`WR-167`).** Each element is searched only when
//!   its own mask bit is set; indices beyond the mask width have no bit. This corrects
//!   upstream's `1<ii` comparison (`WR-167`).
//! - **Dropped** (no effect on results in the reference build, which defines neither
//!   `SM_DEBUG_CODE` nor active asserts): the debug graphics and dumps, every
//!   `SM_ASSERT*` and `SM_DBG_WARN`, `lFaceIndx` of `SectorClassifyCurveOn` (debug only),
//!   the never-read `dUVScale` of `sm_FaceClassifyUVLine` (its
//!   `ApproxDerivativeLengths` call is kept for its [`SolidError::Unported`]).
//! - **Unported callees.** Only through callees (`SmEdgeuse::EvaluateBinormal` is wired
//!   to `topology.edgeuse_p3`, whose own stubs propagate).
//! - **Loops.** The trimmed-face search (WR-588) takes its cells from an explicit
//!   stack, not recursion, bounded at `FACE_EXTREME_MAX_DEPTH` (16 halvings) and
//!   `FACE_EXTREME_MAX_CELLS` (4096 cells); a cell past either counts with its own bound.
//!   Not the fork's (#37200): a B-spline face's cells left at the cell limit are searched on,
//!   the one with the greatest bound first, up to as many again ([`greatest_first`]).
//!   Not the fork's (#21660): on a surface open both ways the search starts from the box of
//!   the face's UV trims, not the surface's whole domain; a cell no trim box meets whose
//!   middle is outside the face is set aside; a surface without a subpatch (an offset) is
//!   bounded and tested for monotony over a cell by the enclosure of its definition; and a
//!   cell at the limits counts with a bound, never with the solver's value at a point off
//!   the face.
//!   Not the fork's (#14452): each cell of a B-spline face open both ways is solved on its
//!   exact subpatch over the cell, not on the whole surface (a solve's control-net guesses
//!   read every control point of the surface it is given), and a cell whose subpatch's
//!   control points reach no higher than the box so far is skipped unsolved. A cell whose
//!   subpatch gives no solution is divided, and at the limits counts with that bound, its
//!   control-point hull raised by the subpatch's rounding (its loose box when that has no
//!   finite bound, a typed error when neither has).
//!   Not the fork's (#13753): such a cell is set aside only on bounds (its control
//!   points' greatest; their least, with every solution classified outside; or a
//!   monotone net), a solve's value at a point in the face only raising the box so far,
//!   and at the limits it counts with its own bound; a way along which its control
//!   values are level is not halved. The fork set a cell aside on its solve's value,
//!   which the surface takes but need not be its greatest.
//!   Not the fork's (#23004): the cells of a face closed in a way are decided so as well.
//!   A closed loop's net has a subpatch over each of its cells, and a ridge inside such a
//!   face (a loft's bulge past its sections' major axis) takes no value of a solve's, so
//!   the fork set every cell aside on the box so far and left the bulge out.
//!   Not the fork's (#18809): a procedural blend cell whose net hull, raised by its
//!   extraction rounding and definition certificate, cannot enlarge the box is skipped
//!   before solving on the definition, whether the surface is open or closed.
//!   Not the fork's (#14460): a cell is divided only the ways a knot lies inside it while
//!   either way has one, halved both ways only once it lies within one span each way.
//!   Not the fork's (#16356): a cell set aside as monotone leaves its rising side to the
//!   cell across, which may have been set aside rising toward it too (a C0 ridge) or along
//!   it; those sides are searched in one parameter afterwards, and those corners evaluated
//!   (`hold_set_aside_sides`). Its pieces are an explicit stack, divided at most
//!   [`SIDE_MAX_DEPTH`] times, whose pieces count against the cell limit among themselves.
//!   The step-off loops keep upstream's bounds (20 rounds in the sector
//!   classification; its UV fallback doubles the step-off until it leaves the curve
//!   interval, and stops after [`MAX_UV_STEP_OFF_ROUNDS`] rounds when the curve
//!   derivative vanishes and the step-off never clamps). The bisector tries at most 6
//!   angles per edge use. No recursion.

mod greatest_first;

use crate::math::det;
use std::collections::{BTreeMap, BTreeSet};

use crate::blend::fillet_section::interval::{round_up, Ivl};
use crate::blend::fillet_section::series::V3;
use crate::curve::crv_on_surf::CrvOnSurf;
use crate::curve::curve::p2::{euclidian_step_off, CurveKind, StepOff};
use crate::curve::curve::Curve;
use crate::curve::line::Line;
use crate::error::query::QueryFailure;
use crate::error::{ignored, EntityRef, Result, SolidError};
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::extent3d::Extent3d;
use crate::geom::global_solver::{SolutionRequested, SolverOperation};
use crate::geom::point_set::PointContainment;
use crate::geom::pseudo_box::PseudoBox;
use crate::geom::solution_array::OperandObject;
use crate::geom::tol::{
    contact_tol_3d, is_degenerate_vec3, scaled_zero2, xsect_tol_3d_from_zones, zone_tol3d,
};
use crate::geom::vector2d::Vec2;
use crate::heal::face_props::{ClassifyLoopIo, ContainmentType, FaceProps, LoopObject, SS_NONE};
use crate::heal::face_props::{SS_UMAX, SS_UMIN, SS_VMAX, SS_VMIN};
use crate::intersect::curve_class::p1::CurveClassification;
use crate::intersect::curve_class::p2::ResetOptions;
use crate::intersect::point_class::{
    ClassGeometry, ClassObject, PointClassType, PointClassification,
};
use crate::kernel::Kernel;
use crate::math::{max2, min3, Point2, Point3, Vec3, EFF_ZERO, EFF_ZERO_SQ, EFF_ZERO_SQRT, PI};
use crate::nurbs::b_spline_surface::BSplineSurface;
use crate::nurbs::b_spline_surface::BSplineSurfaceForm;
use crate::nurbs::b_spline_surface::BoundingBoxRequest;
use crate::nurbs::b_spline_surface::SurfParamType;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::nurbs::knots::Side;
use crate::nurbs::math::gamma;
use crate::query::brep::LazyBrep;
use crate::query::curve_surface_gap::NetSurface;
use crate::query::edge as qe;
use crate::query::face::p2::{
    curve_on_classify, curve_on_classify_cached, curve_on_classify_mut, face_vertices,
    point_classify, point_classify_prepared, CurveOnClassifyBrep, CurveOnClassifyCache,
    CurveOnClassifyObjects, PointClassifyOptions,
};
use crate::query::r#loop::contains_uv_point;
use crate::surface::plane::Plane;
use crate::surface::surface::p2::SurfaceEval;
use crate::surface::surface::p4::global_point_solve_starts;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::p7::{approx_derivative_lengths, drop_vectors_at};
use crate::surface::surface::{Surface, SurfaceKind};
use crate::surface::surface_point_solve::p1::SurfPtGlobalSolver;
use crate::surface::volume::Volume;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::edgeuse::p2::BinormalEval;
use crate::topology::topology_traverser::face_edges;
use crate::topology::{edge as topo_edge, loopuse, vertexuse};
use crate::topology::{Brep, EdgeId, EdgeuseId, FaceId, LoopId};

const OP_TIGHT: &str = "query::face::p3::calculate_tight_bounding_box";
const OP_UV_LINE: &str = "query::face::p3::face_classify_uv_line";
const OP_BISECTOR: &str = "query::face::p3::find_and_classify_loop_bisector";
const OP_SECTOR: &str = "query::face::p3::sector_classify_curve_on";
const OP_OBJECTS: &str = "query::face::p3::LoopObjectCurves";

// `SM_ERR_INVALID_INPUT`.

/// The most step-off rounds of the sector classification (`lCount < 20`).
const MAX_STEP_OFF_ROUNDS: u32 = 20;

/// The most rounds of the UV fallback of [`sector_classify_curve_on`] when the curve's
/// derivative vanishes at its end (upstream doubles the step-off until
/// `EuclidianStepOff` clamps, which a curve that never gets that far from its start
/// point would not do). Far above what a doubling step-off of a finite curve needs.
pub const MAX_UV_STEP_OFF_ROUNDS: u32 = 2048;

/// The reason of the [`SolidError::InvalidInput`] of a handle type that cannot name
/// the curves a classification makes ([`LoopObjectCurves`]).
pub const NO_CURVE_HANDLES: &str = "the classification handle type cannot name its curves";

fn null(operation: &'static str, reason: &'static str) -> SolidError {
    SolidError::invalid_input(operation, reason)
}

/// `return(SM_ERR_INVALID_INPUT)` over the vector operation's error `cause`, which stays
/// the cause.
fn invalid_status(operation: &'static str, cause: SolidError) -> SolidError {
    crate::error::Failure::new(operation, QueryFailure::ZeroLengthVector)
        .caused_by(cause)
        .into_error()
}

/// `SER(v.Unitize())`: the unit vector, or the `SM_ERR_INVALID_INPUT` status of a zero
/// vector.
fn unitize_ser(v: Vec3, operation: &'static str) -> Result<Vec3> {
    v.unitize().map_err(|e| invalid_status(operation, e))
}

/// `SER(a.AngleBetween(b, ang))`: the angle, or the `SM_ERR_INVALID_INPUT` status of a
/// zero vector.
fn angle_ser(a: Vec3, b: Vec3, operation: &'static str) -> Result<f64> {
    a.angle_between(b).map_err(|e| invalid_status(operation, e))
}

/// The point and first derivative of an evaluation (`sPV[0]`, `sPV[1]`).
fn pv(v: &[Vec3], operation: &'static str) -> Result<[Vec3; 2]> {
    match v {
        [p, d, ..] => Ok([*p, *d]),
        _ => Err(null(operation, "short curve evaluation")),
    }
}

/// `SM_IS_BETWEEN(c, a, b)`: `c` strictly inside the open interval between `a` and
/// `b` shrunk by their scaled zero.
fn is_between(c: f64, a: f64, b: f64) -> bool {
    let z = scaled_zero2(&a, &b);
    ((a + z) < c && c < (b - z)) || ((b + z) < c && c < (a - z))
}

/// `SM_RAD2DEG`.
fn rad2deg(r: f64) -> f64 {
    r * (180.0 / PI)
}

/// `SM_DEG2RAD`.
fn deg2rad(d: f64) -> f64 {
    d * (PI / 180.0)
}

/// The face's surface, which upstream dereferences.
fn face_surface<'b>(b: &'b Brep, f: FaceId, operation: &'static str) -> Result<&'b Surface> {
    b.face(f)?
        .surface
        .as_ref()
        .ok_or_else(|| null(operation, "face without surface"))
}

/// The edge of an edge use, which upstream dereferences.
fn eu_edge(b: &Brep, eu: EdgeuseId, operation: &'static str) -> Result<EdgeId> {
    eu1::edge(b, eu)?.ok_or_else(|| null(operation, "edge use without edge"))
}

/// The curve of an edge, which upstream dereferences.
fn edge_curve<'b>(b: &'b Brep, e: EdgeId, operation: &'static str) -> Result<&'b Curve> {
    b.edge(e)?
        .curve
        .as_ref()
        .ok_or_else(|| null(operation, "edge without curve"))
}

/// `EuclidianStepOff` with its status ignored: the parameter found and whether the
/// search was clamped (on a failure, the outputs as upstream initialises them: the
/// start parameter, not clamped).
fn step_off(
    k: &Kernel,
    curve: &Curve,
    interval: &Extent1d,
    start_param: f64,
    orient: OrientType,
    distance: f64,
    tol_3d: f64,
) -> Result<StepOff> {
    Ok(ignored(euclidian_step_off(
        k,
        curve,
        interval,
        start_param,
        orient == OrientType::Same,
        distance,
        tol_3d,
    ))?
    .unwrap_or(StepOff {
        converged: false,
        clamped: false,
        end_param: start_param,
    }))
}

// ---- surface boxes of the face's surface ----------------------------------------------------

/// Whether `s` is a surface whose box `SmBSplineSurface::CalculateBoundingBox` makes
/// (expanding it by its face's tolerance).
fn has_b_spline_box(s: &Surface) -> bool {
    matches!(
        s.kind(),
        SurfaceKind::BSpline(_)
            | SurfaceKind::Plane(_)
            | SurfaceKind::SurfOfRevolution(_)
            | SurfaceKind::SurfOfExtrusion(_)
            | SurfaceKind::Cone(_)
            | SurfaceKind::Sphere(_)
            | SurfaceKind::Torus(_)
    )
}

/// The zone tolerance the B-spline box override expands by when `s` is owned by a
/// face: that face's tolerance (`GetFace()->GetTolerance()`); `None` without face
/// owner.
fn owning_face_tolerance(b: &Brep, f: FaceId, s: &Surface) -> Result<Option<f64>> {
    Ok(if has_b_spline_box(s) && s.face()?.is_some() {
        Some(b.face(f)?.tolerance)
    } else {
        None
    })
}

/// `pSurface->IsPlanar(dTol3d)` of face `f`'s surface.
pub(crate) fn surface_is_planar(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    s: &Surface,
    tol_3d: f64,
) -> Result<bool> {
    let base = match s.kind_with_nurb(k)? {
        SurfaceKind::BSpline(bs) => Some(bs),
        SurfaceKind::SurfOfRevolution(r) => Some(r.base()),
        SurfaceKind::SurfOfExtrusion(r) => Some(r.base()),
        SurfaceKind::Cone(c) => Some(c.rev().base()),
        SurfaceKind::Sphere(s) => Some(s.base().base()),
        SurfaceKind::Torus(s) => Some(s.base().base()),
        _ => None,
    };
    if let (Some(bs), Some(face_tol)) = (base, owning_face_tolerance(b, f, s)?) {
        // SmSurface::IsPlanar: the planarity of the PseudoBox of
        // CalculateBoundingBox(GetNaturalUVDomain()), expanded by the face tolerance
        let req = BoundingBoxRequest {
            normal: false,
            pseudo: true,
            polar: false,
            pseudo_guess: None,
            polar_guess: None,
            expand_by_zone_tol: false,
            expand_tolerance: None,
        };
        let pseudo =
            ignored(bs.calculate_bounding_box(k, &s.natural_uv_domain_with_nurb(k)?, &req))?
                .and_then(|r| r.pseudo)
                .map_or_else(PseudoBox::new, |mut p| {
                    p.expand_absolute(face_tol);
                    p
                });
        return Ok(pseudo.is_planar(tol_3d).is_planar);
    }
    Ok(s.is_planar(k, tol_3d)?.is_planar)
}

/// `pSurface->CalculateBoundingBox(crUVDomain, &sBox)` (axis-aligned box only, expanded
/// by the zone tolerance) of face `f`'s surface.
pub(crate) fn surface_bounding_box(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    s: &Surface,
    uv_domain: &Extent2d,
) -> Result<Extent3d> {
    let face_tol = owning_face_tolerance(b, f, s)?;
    let boxes = s.calculate_bounding_box(k, uv_domain, [true, false, false], face_tol.is_none())?;
    let mut normal = boxes.normal_box.unwrap_or_default();
    if let Some(t) = face_tol {
        normal.expand_absolute(t);
    }
    Ok(normal)
}

// ---- coordinate bound (HANG-29) ---------------------------------------------------------------

/// The loose axis-aligned edge box [`check_face_coordinates`] reads.
const EDGE_NORMAL_BOX: crate::nurbs::b_spline_curve::BoundingBoxRequest =
    crate::nurbs::b_spline_curve::BoundingBoxRequest {
        normal: true,
        pseudo: false,
        polar: false,
    };

/// Refuses a face whose geometry reaches a coordinate beyond
/// [`crate::limits::MAX_COORDINATE_MAGNITUDE`] (`1e150`): its vertex points, the loose
/// boxes of its edges and the loose box of its surface over the face's UV domain. The
/// face queries that classify points on the face run it first
/// ([`calculate_tight_bounding_box`], [`crate::query::face::p1::point_3d_classify`],
/// [`crate::query::face::p1::edge_curve_on_classify`]): upstream creates the face's UV
/// trim curves there, and with such a coordinate `GlobalCoincidenceChecker` under
/// `CreateUVTrimCurve` does not return (HANG-29; nightly fuzz `query.face_p1`
/// `fuzz00201`, a B-spline face with a control point of `1e300`). A lookup that fails
/// here is left to the query itself, which reports it in upstream's order.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] (`operation`) for such a face.
pub fn check_face_coordinates(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    operation: &'static str,
) -> Result<()> {
    // (not upstream) the kept outline of a face with many edges has the answer for them
    if super::outline_memo::outline(k, b, f).is_some_and(|o| o.within_bound()) {
        return check_face_coordinates_checked(k, b, f, true, operation);
    }
    let refuse = || {
        Err(SolidError::invalid_input(
            operation,
            "face geometry coordinate above 1e150 (HANG-29)",
        ))
    };
    let Ok(face) = b.face(f) else {
        return Ok(());
    };
    let vertices = face_vertices(b, f, false, None).unwrap_or_default();
    let edges = face_edges(b, f).unwrap_or_default();
    if outline_within_coordinate_bound(k, b, &vertices, &edges) == Some(false) {
        return refuse();
    }
    if let Some(s) = face.surface.as_ref() {
        let uv_domain = face.uv_domain;
        if surface_bounding_box(k, b, f, s, &uv_domain)
            .is_ok_and(|e| box_exceeds_coordinate_bound(&e))
        {
            return refuse();
        }
    }
    Ok(())
}

/// Refuses a single loop use whose vertices or loose edge boxes reach a coordinate beyond
/// [`crate::limits::MAX_COORDINATE_MAGNITUDE`] (`1e150`, HANG-29), matching the per-entity
/// checks of [`check_face_coordinates`] for incremental face caches.
pub(crate) fn check_loopuse_coordinates(
    k: &Kernel,
    b: &Brep,
    lu: crate::topology::LoopuseId,
    operation: &'static str,
) -> Result<()> {
    use crate::limits::exceeds_coordinate_bound as beyond;
    let point_beyond = |p: Point3| beyond(p.x) || beyond(p.y) || beyond(p.z);
    let box_beyond = |e: &Extent3d| {
        (0..3).any(|i| {
            let (lo, hi) = (e.min_at(i), e.max_at(i));
            lo <= hi && (beyond(lo) || beyond(hi))
        })
    };
    let refuse = || {
        Err(SolidError::invalid_input(
            operation,
            "face geometry coordinate above 1e150 (HANG-29)",
        ))
    };
    for v in loopuse::vertices(b, lu, None)
        .unwrap_or_default()
        .into_iter()
        .flatten()
    {
        if b.vertex(v).is_ok_and(|v| point_beyond(v.point)) {
            return refuse();
        }
    }
    for e in loopuse::edges(b, lu, None)
        .unwrap_or_default()
        .into_iter()
        .flatten()
    {
        if let Ok(boxes) = qe::calculate_bounding_box(k, b, e, EDGE_NORMAL_BOX, false) {
            if boxes.normal.as_ref().is_some_and(box_beyond) {
                return refuse();
            }
        }
    }
    Ok(())
}

/// Whether the points of `vertices` and the loose boxes of `edges` are within the bound of
/// [`check_face_coordinates`]. `None` where none is beyond it but one could not be read or boxed
/// (a cancelled box too): that is left to the query itself, and proves nothing to keep.
pub(crate) fn outline_within_coordinate_bound(
    k: &Kernel,
    b: &Brep,
    vertices: &[crate::topology::VertexId],
    edges: &[EdgeId],
) -> Option<bool> {
    use crate::limits::exceeds_coordinate_bound as beyond;
    let mut all_read = true;
    for &v in vertices {
        match b.vertex(v).map(|v| v.point) {
            Ok(p) if beyond(p.x) || beyond(p.y) || beyond(p.z) => return Some(false),
            Ok(_) => {}
            Err(_) => all_read = false,
        }
    }
    for &e in edges {
        match qe::calculate_bounding_box(k, b, e, EDGE_NORMAL_BOX, false) {
            Ok(b) if b.normal.as_ref().is_some_and(box_exceeds_coordinate_bound) => {
                return Some(false)
            }
            Ok(_) => {}
            Err(_) => all_read = false,
        }
    }
    all_read.then_some(true)
}

pub(crate) fn box_exceeds_coordinate_bound(e: &Extent3d) -> bool {
    use crate::limits::exceeds_coordinate_bound as beyond;
    (0..3).any(|i| {
        let (lo, hi) = (e.min_at(i), e.max_at(i));
        lo <= hi && (beyond(lo) || beyond(hi))
    })
}

pub(crate) fn check_face_coordinates_checked(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    verts_and_edges_checked: bool,
    operation: &'static str,
) -> Result<()> {
    if !verts_and_edges_checked {
        return check_face_coordinates(k, b, f, operation);
    }
    let Ok(face) = b.face(f) else {
        return Ok(());
    };
    if let Some(s) = face.surface.as_ref() {
        let uv_domain = face.uv_domain;
        if surface_bounding_box(k, b, f, s, &uv_domain)
            .is_ok_and(|e| box_exceeds_coordinate_bound(&e))
        {
            return Err(SolidError::invalid_input(
                operation,
                "face geometry coordinate above 1e150 (HANG-29)",
            ));
        }
    }
    Ok(())
}

// ---- SmFace::CalculateTightBoundingBox --------------------------------------------------------

/// `SmFace::CalculateTightBoundingBox`: the box of the face's vertices, grown by the
/// tight box of every face edge; unless the surface is planar (`SM_EFF_ZERO`) or its
/// loose box over the face's UV domain already lies inside, grown by the surface points
/// that maximise the signed distance along `±x`, `±y`, `±z` inside the face's trim
/// (`face_directed_max`; not upstream, WR-588, #1799: upstream takes the surface's global
/// solve over the face's domain and keeps the solutions that classify on the face, not
/// `SM_PC_UNKNOWN`, so a face whose surface peaks outside the trim was boxed too small).
///
/// # Errors
///
/// `SM_ERR_NULL_POINTER`-like [`SolidError::InvalidInput`] for a face without surface;
/// [`SolidError::InvalidInput`] for a face with a coordinate above `1e150` (HANG-29,
/// [`check_face_coordinates`]); those of [`face_vertices`], the edge boxes ([`qe::calculate_tight_bounding_box`]),
/// the planarity test and the surface's loose box; [`SolidError::Unported`] from the
/// cells' solves and point classifications.
pub fn calculate_tight_bounding_box<'a>(
    k: &Kernel,
    b: impl Into<LazyBrep<'a>>,
    f: FaceId,
) -> Result<Extent3d> {
    let mut lb = b.into();
    let prepared_only = matches!(lb, LazyBrep::Prepared(_));
    let salt = super::bounds_memo::salt(k, lb.get());
    if !prepared_only {
        if let Some(d) = salt.and_then(|s| super::bounds_memo::face_digest(lb.get(), f, s)) {
            if let Some(super::bounds_memo::FaceBox::Exact(exact)) =
                super::bounds_memo::lookup(k, d)
            {
                return Ok(exact);
            }
        }
    }
    let mut face_bbox = Extent3d::new();
    calculate_tight_bounding_box_into(k, &mut lb, f, &mut face_bbox)?;
    if let Some(after) = salt.and_then(|s| super::bounds_memo::face_digest(lb.get(), f, s)) {
        super::bounds_memo::insert(k, after, super::bounds_memo::FaceBox::Exact(face_bbox));
    }
    Ok(face_bbox)
}

/// Fast path for an analytic planar face (`SurfaceKind::Plane`) with at least one edge carrying a
/// curve: its vertices and edges are already in the B-rep's tight box, so it adds nothing beyond
/// them while still enforcing the HANG-29 coordinate bound on its surface.
pub(crate) fn analytic_plane_adds_nothing(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    verts_and_edges_checked: bool,
) -> Result<bool> {
    let Ok(face) = b.face(f) else {
        return Ok(false);
    };
    let Some(surface) = face.surface.as_ref() else {
        return Ok(false);
    };
    if !matches!(surface.kind(), SurfaceKind::Plane(_)) {
        return Ok(false);
    }
    check_face_coordinates_checked(k, b, f, verts_and_edges_checked, OP_TIGHT)?;
    for e in face_edges(b, f)? {
        if b.edge(e)?.curve.is_some() {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether [`calculate_tight_bounding_box_into`] of `f` could add nothing to its B-rep's
/// tight box once that holds every vertex and every edge's tight box (or the edge's loose
/// box lay inside it): so for a planar face with an edge that has a curve, whose own box
/// is its vertices and those edge boxes alone. A face without such an edge is bounded by
/// its surface over its domain, and a curved face by its surface too: both are `false`.
/// It makes the same coordinate and surface checks first, so those refusals stay.
///
/// # Errors
///
/// Those of the checks, the face's edges and the planarity test.
pub(crate) fn adds_nothing_to_brep_box(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    verts_and_edges_checked: bool,
) -> Result<bool> {
    check_face_coordinates_checked(k, b, f, verts_and_edges_checked, OP_TIGHT)?;
    let surface = face_surface(b, f, OP_TIGHT)?.clone_for_evaluation()?;
    let mut has_curve = false;
    for e in face_edges(b, f)? {
        if b.edge(e)?.curve.is_some() {
            has_curve = true;
            break;
        }
    }
    Ok(has_curve && surface_is_planar(k, b, f, &surface, EFF_ZERO)?)
}

/// The loose box of an edge's curve, as the B-rep's edge pass asks for it.
const EDGE_LOOSE_BOX: crate::nurbs::b_spline_curve::BoundingBoxRequest =
    crate::nurbs::b_spline_curve::BoundingBoxRequest {
        normal: true,
        pseudo: false,
        polar: false,
    };

/// Grows `brep_bbox` by what the tight box of the cone or cylinder face `f` holds outside
/// it, without solving the tight boxes of the face's edges: `true` when done, `false` (and
/// `brep_bbox` as it was) when `f` is not a cone face whose edges all have curves, or when
/// the cone's check falls back, so that the caller solves the face (#23166's holes).
///
/// `brep_bbox` must hold every vertex of the B-rep and, for each edge, its tight box or a
/// loose box of its curve, as the vertex and edge passes of
/// [`crate::query::brep::calculate_tight_bounding_box`] leave it. For such a face,
/// [`calculate_tight_bounding_box_into`] is its vertices and its edges' tight boxes, which
/// `brep_bbox` holds already (an edge's tight box lies in its curve's loose box, with its
/// vertices), and the candidate points of [`cone_tight_box_complete`] that classify inside
/// the face (#22664: a linear coordinate on a ruling is affine, so its extremes over the
/// face lie on the face's edges, its UV domain's ends or the apex). Those candidates are
/// tested here against `brep_bbox`: a point inside it adds nothing to it, and a point
/// outside it is classified as the face's own box would classify it. The face's axial
/// levels are read from its vertices and its edges' loose boxes, not their tight boxes;
/// for a rim square to the cone's axis that is the same level, as its control points lie
/// in its plane. Each candidate is a point of the surface, added only when it classifies
/// inside the face, so the box holds no point the face does not reach.
///
/// # Errors
///
/// Those of [`check_face_coordinates`], the face's edges and vertices, the edges' loose
/// boxes, and [`cone_tight_box_complete`]'s conversions and point classifications.
/// Outcome of an analytic cone/sphere shortcut in [`crate::query::brep::calculate_tight_bounding_box`].
#[derive(Clone, Copy, Debug)]
pub(crate) enum AnalyticFaceBox {
    /// Not applicable or fell back; caller should solve the face normally.
    NotHandled,
    /// Face handled and merged into `brep_bbox`; not memoized as a contained upper bound.
    Handled,
    /// Face handled and merged into `brep_bbox`, with certified upper bound `upper` (`face_tight_box ⊆ upper`)
    /// suitable for [`super::bounds_memo::FaceBox::Contained`].
    Contained(Extent3d),
}

pub(crate) fn cone_face_into_brep_box(
    k: &Kernel,
    lb: &mut LazyBrep<'_>,
    f: FaceId,
    verts_and_edges_checked: bool,
    edge_boxes: &std::collections::HashMap<EdgeId, Extent3d>,
    brep_bbox: &mut Extent3d,
) -> Result<AnalyticFaceBox> {
    let b = lb.get();
    if !matches!(face_surface(b, f, OP_TIGHT)?.kind(), SurfaceKind::Cone(_)) {
        return Ok(AnalyticFaceBox::NotHandled);
    }
    check_face_coordinates_checked(k, b, f, verts_and_edges_checked, OP_TIGHT)?;
    let edges = face_edges(b, f)?;
    if edges.is_empty() {
        return Ok(AnalyticFaceBox::NotHandled);
    }
    let mut levels = Extent3d::new();
    for v in face_vertices(b, f, false, None)? {
        levels.add_point(b.vertex(v)?.point);
    }
    for e in edges {
        if b.edge(e)?.curve.is_none() {
            return Ok(AnalyticFaceBox::NotHandled);
        }
        if let Some(&cached) = edge_boxes.get(&e) {
            levels = levels.union(&cached);
        } else if let Some(loose) =
            qe::calculate_bounding_box(k, b, e, EDGE_LOOSE_BOX, false)?.normal
        {
            levels = levels.union(&loose);
        }
    }
    // (a copy that keeps the owning face: the point classifications may edit the B-rep)
    let surface = face_surface(b, f, OP_TIGHT)?.clone_for_evaluation()?;
    let SurfaceKind::Cone(cone) = surface.kind() else {
        return Ok(AnalyticFaceBox::NotHandled);
    };
    let face_zone_tol_3d = zone_tol3d(k, b.face(f)?.tolerance);
    let uv_domain = b.face(f)?.uv_domain;
    if levels.is_contained_by(brep_bbox, 0.0) {
        let mut own = levels;
        if !cone_tight_box_complete(
            k,
            lb,
            f,
            cone,
            &uv_domain,
            face_zone_tol_3d,
            &levels,
            &mut own,
        )? {
            return Ok(AnalyticFaceBox::NotHandled);
        }
        *brep_bbox = brep_bbox.union(&own);
        return Ok(AnalyticFaceBox::Contained(own));
    }
    let mut grown = *brep_bbox;
    if !cone_tight_box_complete(
        k,
        lb,
        f,
        cone,
        &uv_domain,
        face_zone_tol_3d,
        &levels,
        &mut grown,
    )? {
        return Ok(AnalyticFaceBox::NotHandled);
    }
    *brep_bbox = grown;
    Ok(AnalyticFaceBox::Handled)
}

/// Grows `brep_bbox` by what the tight box of the sphere face `f` holds outside it, without
/// solving the tight boxes of the face's edges: `true` when done, `false` (and `brep_bbox`
/// as it was) when `f` is not a sphere face whose edges all have curves, or when the
/// sphere's check falls back, so that the caller solves the face (#24861).
///
/// `brep_bbox` must hold every vertex of the B-rep and, for each edge, its tight box or a
/// loose box of its curve, as the vertex and edge passes of
/// [`crate::query::brep::calculate_tight_bounding_box`] leave it. Every interior extremum
/// of a linear coordinate on a sphere is one of the six cardinal points `O ± r e_i`, and
/// any other extremum lies on the face's boundary edges (already in `brep_bbox`) or its
/// untrimmed UV domain boundary ([`sphere_tight_box_complete`]). Each candidate is added
/// only when it classifies inside the face, so the box holds no point the face does not
/// reach.
///
/// # Errors
///
/// Those of [`check_face_coordinates`], the face's edges, and [`sphere_tight_box_complete`].
pub(crate) fn sphere_face_into_brep_box(
    k: &Kernel,
    lb: &mut LazyBrep<'_>,
    f: FaceId,
    verts_and_edges_checked: bool,
    edge_boxes: &std::collections::HashMap<EdgeId, Extent3d>,
    brep_bbox: &mut Extent3d,
) -> Result<AnalyticFaceBox> {
    let b = lb.get();
    if !matches!(face_surface(b, f, OP_TIGHT)?.kind(), SurfaceKind::Sphere(_)) {
        return Ok(AnalyticFaceBox::NotHandled);
    }
    check_face_coordinates_checked(k, b, f, verts_and_edges_checked, OP_TIGHT)?;
    let edges = face_edges(b, f)?;
    if edges.is_empty() {
        return Ok(AnalyticFaceBox::NotHandled);
    }
    let mut levels = Extent3d::new();
    for v in face_vertices(b, f, false, None)? {
        levels.add_point(b.vertex(v)?.point);
    }
    for e in edges {
        if b.edge(e)?.curve.is_none() {
            return Ok(AnalyticFaceBox::NotHandled);
        }
        if let Some(&cached) = edge_boxes.get(&e) {
            levels = levels.union(&cached);
        } else if let Some(loose) =
            qe::calculate_bounding_box(k, b, e, EDGE_LOOSE_BOX, false)?.normal
        {
            levels = levels.union(&loose);
        }
    }
    let surface = face_surface(b, f, OP_TIGHT)?.clone_for_evaluation()?;
    let SurfaceKind::Sphere(sphere) = surface.kind() else {
        return Ok(AnalyticFaceBox::NotHandled);
    };
    let face_zone_tol_3d = zone_tol3d(k, b.face(f)?.tolerance);
    let uv_domain = b.face(f)?.uv_domain;
    if levels.is_contained_by(brep_bbox, 0.0) {
        let mut own = levels;
        if !sphere_tight_box_complete(k, lb, f, sphere, &uv_domain, face_zone_tol_3d, &mut own)? {
            return Ok(AnalyticFaceBox::NotHandled);
        }
        *brep_bbox = brep_bbox.union(&own);
        return Ok(AnalyticFaceBox::Contained(own));
    }
    let mut grown = *brep_bbox;
    if !sphere_tight_box_complete(k, lb, f, sphere, &uv_domain, face_zone_tol_3d, &mut grown)? {
        return Ok(AnalyticFaceBox::NotHandled);
    }
    *brep_bbox = grown;
    Ok(AnalyticFaceBox::Handled)
}

/// [`calculate_tight_bounding_box`] into the caller's `face_bbox` (`rFaceBBox`), for
/// callers that ignore the status: as upstream, the box of the vertices and edges is
/// written before the surface's part is computed, so a failure there leaves that box;
/// a failure before it (vertices, edge boxes) leaves `face_bbox` as it was.
///
/// # Errors
///
/// Those of [`calculate_tight_bounding_box`].
pub fn calculate_tight_bounding_box_into(
    k: &Kernel,
    lb: &mut LazyBrep<'_>,
    f: FaceId,
    out: &mut Extent3d,
) -> Result<()> {
    let b = lb.get();
    // HANG-29: refuse coordinates the point classifications below cannot handle
    check_face_coordinates(k, b, f, OP_TIGHT)?;
    let mut face_bbox = Extent3d::new();

    // (a copy that keeps the owning face: the point classifications below may edit
    // the B-rep)
    let surface = &face_surface(b, f, OP_TIGHT)?.clone_for_evaluation()?;
    let face_zone_tol_3d = zone_tol3d(k, b.face(f)?.tolerance);

    // Method: get the bounding box of the Vertices.
    // Then get the tight box of each Edge and union it in.
    // Then get our surface's loose BBox (cheap).
    // If it's not entirely contained in the box so far,
    // calculate its tight box and union it in.

    // Vertices:
    for v in face_vertices(b, f, false, None)? {
        face_bbox.add_point(b.vertex(v)?.point);
    } // end loop on Vertices

    // Edges:
    // (not upstream: whether an edge gave a box; an edge without curve gives none, as
    // upstream's `CalculateTightBoundingBox` returns without setting it)
    let mut has_edge_boxes = false;
    let mut all_edges_boxed = true;
    for e in face_edges(b, f)? {
        // Get this Edge's tight box
        if let Some(e_bbox) = qe::calculate_tight_bounding_box(k, b, e)? {
            has_edge_boxes = true;
            face_bbox = face_bbox.union(&e_bbox);
        } else {
            all_edges_boxed = false;
        }
    } // end loop on Edges

    // Not upstream: a face with no edge box (no edge: its trim was smaller than the
    // tolerance, or a loop of a lone vertex; or edges without curves) has a box so far of
    // its vertices at most. The search below stands on that box: it passes over a cell
    // that is monotone, or wholly outside the face, because the edges already hold the
    // extreme. Without edge boxes that premise fails: an empty box's inverted bounds would
    // come back as points (+-1e20 on every axis), and a vertex's point would cut the face
    // short. A plane's early return below would leave the box empty too. The face's points
    // are the surface's over the face's domain, so each side is that domain's own bound as
    // the search bounds a cell it leaves unsolved (`unsolved_cell_top`): the control-point
    // hull of the surface's subpatch over the domain plus its rounding, else the surface's
    // loose box over it. A plane evaluates analytically, not through that subpatch's base,
    // so its analytic box ([`plane_evaluation_box`]) is unioned in. The vertices are
    // unioned in. Over the whole domain the hull can be loose (a sphere or torus face
    // bounded only by lone vertices); it holds the face, which is what the box must do.
    if !has_edge_boxes {
        let uv_domain = b.face(f)?.uv_domain;
        let patch = cell_patch(k, surface, &uv_domain)?;
        let top = |dir: Vec3| -> Result<f64> {
            let hull = patch.as_ref().and_then(|p| patch_hull_max(p, dir));
            unsolved_cell_top(k, lb, f, surface, &uv_domain, hull, dir)
        };
        let max = Point3::new(
            top(Vec3::new(1.0, 0.0, 0.0))?,
            top(Vec3::new(0.0, 1.0, 0.0))?,
            top(Vec3::new(0.0, 0.0, 1.0))?,
        );
        let min = Point3::new(
            -top(Vec3::new(-1.0, 0.0, 0.0))?,
            -top(Vec3::new(0.0, -1.0, 0.0))?,
            -top(Vec3::new(0.0, 0.0, -1.0))?,
        );
        let mut hull_box = Extent3d::from_points(min, max);
        if let SurfaceKind::Plane(plane) = surface.kind() {
            let analytic = plane_evaluation_box(plane, &uv_domain).ok_or_else(|| {
                SolidError::invalid_input(
                    OP_TIGHT,
                    "a planar face without edges has no finite box over its domain",
                )
            })?;
            hull_box = hull_box.union(&analytic);
        }
        *out = if is_empty_box(&face_bbox) {
            hull_box
        } else {
            face_bbox.union(&hull_box)
        };
        return Ok(());
    }

    // Set output to what we have so far.
    *out = face_bbox;

    // Now the surface.
    // If it's a plane, then we're done.
    if surface_is_planar(k, b, f, surface, EFF_ZERO)? {
        return Ok(());
    }

    // #22664 / #24861: a cone, cylinder or sphere face has an exact closed-form finite set
    // of interior and UV-boundary extrema. When every edge already contributed its tight
    // box and those candidates are accounted for, no `face_directed_max` global surface
    // solve is needed.
    let uv_domain = b.face(f)?.uv_domain;
    if all_edges_boxed {
        let levels = face_bbox;
        let mut grown = face_bbox;
        let done = match surface.kind() {
            SurfaceKind::Cone(cone) => cone_tight_box_complete(
                k,
                lb,
                f,
                cone,
                &uv_domain,
                face_zone_tol_3d,
                &levels,
                &mut grown,
            )?,
            SurfaceKind::Sphere(sphere) => sphere_tight_box_complete(
                k,
                lb,
                f,
                sphere,
                &uv_domain,
                face_zone_tol_3d,
                &mut grown,
            )?,
            _ => false,
        };
        if done {
            face_bbox = grown;
            *out = face_bbox;
            return Ok(());
        }
    }

    // First check the approximate box.
    let srf_bbox = surface_bounding_box(k, lb.get(), f, surface, &uv_domain)?;
    if srf_bbox.is_contained_by(&face_bbox, 0.0) {
        return Ok(());
    }

    // WR-588 (#1799; tangency-labs/smlib@9d44c1b): the face's own extremes inside
    // its trim (`sm_FaceDirectedMax`), not the surface's global ones alone. The starting
    // values are the box of the vertices and edges, as the fork's.
    let (lo, hi) = (face_bbox.min(), face_bbox.max());
    // (not upstream: the six searches worked out beside each other where the face needs no
    // edit, [`directed_maxes_beside`]; else one after another, as before)
    let starts = [
        (Vec3::new(1.0, 0.0, 0.0), hi.x),
        (Vec3::new(-1.0, 0.0, 0.0), -lo.x),
        (Vec3::new(0.0, 1.0, 0.0), hi.y),
        (Vec3::new(0.0, -1.0, 0.0), -lo.y),
        (Vec3::new(0.0, 0.0, 1.0), hi.z),
        (Vec3::new(0.0, 0.0, -1.0), -lo.z),
    ];
    let tops = if let Some(tops) =
        directed_maxes_beside(k, lb.get(), f, &uv_domain, face_zone_tol_3d, &starts)
    {
        tops
    } else {
        let mut tops = [0.0; 6];
        for (top, &(dir, best)) in tops.iter_mut().zip(&starts) {
            *top = face_directed_max(k, lb, f, surface, &uv_domain, face_zone_tol_3d, dir, best)?;
        }
        tops
    };
    let [x_max, x_min, y_max, y_min, z_max, z_min] = tops;
    let (x_min, y_min, z_min) = (-x_min, -y_min, -z_min);
    face_bbox.add_point(Point3::new(x_min, y_min, z_min));
    face_bbox.add_point(Point3::new(x_max, y_max, z_max));
    *out = face_bbox;
    Ok(())
}

/// Not upstream: [`calculate_tight_bounding_box_into`]'s six searches for the face's extremes
/// ([`face_directed_max`], one direction and its starting value each of `starts`) worked out
/// beside each other ([`crate::beside::work_out_beside`]), each on the B-rep read only
/// ([`LazyBrep::Prepared`]) and a copy of the face's surface for evaluation, in the
/// directions' order. A search that would make a UV trim or another edit fails there
/// (`PreparationRequired`), as does one that fails at all: then `None`, every answer is
/// dropped, and the caller searches one direction after another as before (and fails where it
/// fails). Where all six are found, no search makes an edit, so each is the search the caller
/// would make, on the same B-rep and surface from the same start: the same extreme, taken with
/// the work it counted. `None` too where the kernel works alone
/// ([`crate::beside::works_alone`]) or the workers do not run.
fn directed_maxes_beside(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    uv_domain: &Extent2d,
    face_zone_tol_3d: f64,
    starts: &[(Vec3, f64); 6],
) -> Option<[f64; 6]> {
    if crate::beside::works_alone(k) {
        return None;
    }
    let made = crate::beside::work_out_beside(k, starts.len(), |wk, i| {
        let &(dir, best) = starts.get(i)?;
        let surface = face_surface(b, f, OP_TIGHT)
            .ok()?
            .clone_for_evaluation()
            .ok()?;
        let mut read = LazyBrep::Prepared(b);
        face_directed_max(
            wk,
            &mut read,
            f,
            &surface,
            uv_domain,
            face_zone_tol_3d,
            dir,
            best,
        )
        .ok()
    })?;
    if made.iter().any(|m| m.answer().is_none()) {
        return None;
    }
    let mut tops = [0.0; 6];
    for (top, m) in tops.iter_mut().zip(made) {
        *top = m.take(k)?;
    }
    Some(tops)
}

/// Whether `e` holds no point: still the inside-out extent of [`Extent3d::new`] on some
/// axis (written so that a NaN bound counts as empty).
fn is_empty_box(e: &Extent3d) -> bool {
    let (lo, hi) = (e.min(), e.max());
    !(lo.x <= hi.x && lo.y <= hi.y && lo.z <= hi.z)
}

/// For a [`Cone`] (or cylinder) face whose edges all have tight boxes, every ruling is a
/// straight line segment `v -> O + R(v)(cos u X + sin u Y) + v Z` with `R(v)` affine in `v`,
/// so any linear height `S(u, v) . dir` attains its extrema on the face's boundary edges, on
/// the face's UV domain boundary (for faces whose complement reaches an untrimmed end circle
/// or seam), or at the cone's apex (#22664).
///
/// Checks only the finite set of analytic candidate points on the UV domain ends (and the
/// apex) that would enlarge `face_bbox`, classifying each against the face's trim. The
/// face's own axial levels are read from `levels`, a box of the face's vertices and edges
/// (the face's box so far, or with the edges' loose boxes in
/// [`cone_face_into_brep_box`]). Returns `Ok(true)` when `face_bbox` is complete, or
/// `Ok(false)` to fall back to [`face_directed_max`] when a required conversion or
/// classification fails.
#[allow(clippy::too_many_arguments)] // the face, its cone and domain, and the two boxes
fn cone_tight_box_complete(
    k: &Kernel,
    lb: &mut LazyBrep<'_>,
    f: FaceId,
    cone: &crate::surface::cone::Cone,
    uv_domain: &Extent2d,
    face_zone_tol_3d: f64,
    levels: &Extent3d,
    face_bbox: &mut Extent3d,
) -> Result<bool> {
    let step_a = match ignored(cone.convert_uv_from_nurbs_to_step(k, uv_domain.min()))? {
        Some(uv) if uv.x.is_finite() && uv.y.is_finite() => uv,
        _ => return Ok(false),
    };
    let step_b = match ignored(cone.convert_uv_from_nurbs_to_step(k, uv_domain.max()))? {
        Some(uv) if uv.x.is_finite() && uv.y.is_finite() => uv,
        _ => return Ok(false),
    };
    let v_lo = step_a.y.min(step_b.y);
    let v_hi = step_a.y.max(step_b.y);
    let (u_lo, u_hi) = if (step_b.x - step_a.x).abs() <= 1e-6 {
        let dom_u = cone.rev.anal_uv_domain.u_interval();
        (dom_u.min(), dom_u.max())
    } else {
        (step_a.x.min(step_b.x), step_a.x.max(step_b.x))
    };
    if !(u_lo.is_finite() && u_hi.is_finite() && v_lo.is_finite() && v_hi.is_finite()) {
        return Ok(false);
    }

    let classify_and_add = |lb: &mut LazyBrep<'_>,
                            step_uv: Point2,
                            pt: Point3,
                            face_bbox: &mut Extent3d|
     -> Result<bool> {
        if !(pt.x.is_finite() && pt.y.is_finite() && pt.z.is_finite()) {
            return Ok(false);
        }
        if face_bbox.contains_point(pt, EFF_ZERO_SQRT) {
            return Ok(true);
        }
        let Some(nurb_uv) = ignored(cone.convert_uv_from_step_to_nurbs(k, step_uv))? else {
            return Ok(false);
        };
        let mut pt_class = PointClassification::new(face_zone_tol_3d);
        let options = PointClassifyOptions {
            src_zone_tol_3d: face_zone_tol_3d,
            do_boundary_intersections: false,
            use_uv_classification: true,
            ..PointClassifyOptions::default()
        };
        let classified = ignored(match lb {
            LazyBrep::Prepared(b) => {
                point_classify_prepared(k, b, f, nurb_uv, &mut pt_class, options).map_err(|e| {
                    match e {
                        SolidError::Unported { .. } => SolidError::PreparationRequired {
                            operation: OP_TIGHT,
                        },
                        e => e,
                    }
                })
            }
            _ => point_classify(k, lb.get_mut()?, f, nurb_uv, &mut pt_class, options),
        })?
        .is_some();
        if !classified {
            return Ok(false);
        }
        // Inside the face only (`SM_PC_FACE`), matching `cell_directed_max`:
        // boundary extrema already come from the vertices and edges, and a
        // tolerance-only `Edge`/`Vertex` hit outside the trim must not enlarge the box.
        if pt_class.point_class() == PointClassType::Face {
            face_bbox.add_point(pt);
        }
        Ok(true)
    };

    // Candidate extrema on the two end circles (v = v_lo, v_hi): the U-domain endpoints plus
    // the stationary angles atan2(Y . dir, X . dir) and +180 deg for each coordinate axis.
    let rx = cone.rev.position.x_axis();
    let ry = cone.rev.position.y_axis();
    let axes = [Vec3::X, Vec3::Y, Vec3::Z];
    let mut angles = Vec::new();
    angles.push(u_lo);
    angles.push(u_hi);
    for dir in axes {
        let a = rx.dot(dir);
        let b = ry.dot(dir);
        if a * a + b * b > 0.0 {
            let base = det::atan2(b, a).to_degrees();
            for shift in [0.0, 180.0] {
                let mut deg = base + shift;
                // Normalize into [u_lo, u_lo + 360).
                deg = u_lo + (deg - u_lo).rem_euclid(360.0);
                if deg >= u_lo - 1e-9 && deg <= u_hi + 1e-9 {
                    angles.push(deg.max(u_lo).min(u_hi));
                }
            }
        }
    }

    // Candidate v-levels: the UV domain ends plus the face's own axial extent from
    // `levels` (covers seam-straddling loops whose UV closing segment lies at the
    // loop's v-bounds strictly inside [v_lo, v_hi]).
    let origin = cone.rev.position.origin();
    let z_axis = cone.rev.position.z_axis();
    let (bmin, bmax) = (levels.min(), levels.max());
    let mut v_box_lo = f64::INFINITY;
    let mut v_box_hi = f64::NEG_INFINITY;
    for &x in &[bmin.x, bmax.x] {
        for &y in &[bmin.y, bmax.y] {
            for &z in &[bmin.z, bmax.z] {
                let v = (Point3::new(x, y, z) - origin).dot(z_axis);
                v_box_lo = v_box_lo.min(v);
                v_box_hi = v_box_hi.max(v);
            }
        }
    }
    let mut v_levels = vec![v_lo, v_hi];
    if v_box_lo.is_finite() && v_box_hi.is_finite() {
        let clo = v_box_lo.max(v_lo).min(v_hi);
        let chi = v_box_hi.max(v_lo).min(v_hi);
        v_levels.push(clo);
        v_levels.push(chi);
        v_levels.push(0.5 * (clo + chi));
    }

    for v in v_levels {
        for &u in &angles {
            let step_uv = Point2::new(u, v);
            let Some(pt) = ignored(cone.evaluate_step_point(step_uv))? else {
                return Ok(false);
            };
            if !classify_and_add(lb, step_uv, pt, face_bbox)? {
                return Ok(false);
            }
        }
    }

    if !cone.is_cylinder() {
        let Some(apex) = ignored(cone.apex(k))? else {
            return Ok(false);
        };
        if !apex.is_cylinder {
            let v_apex =
                -cone.base_radius / det::tan(cone.semi_angle_deg * std::f64::consts::PI / 180.0);
            if !v_apex.is_finite() {
                return Ok(false);
            }
            if v_apex >= v_lo - face_zone_tol_3d && v_apex <= v_hi + face_zone_tol_3d {
                let u_mid = 0.5 * (u_lo + u_hi);
                if !classify_and_add(lb, Point2::new(u_mid, v_apex), apex.point, face_bbox)? {
                    return Ok(false);
                }
            }
        }
    }

    Ok(true)
}

/// For a [`crate::surface::sphere::Sphere`] face whose edges all have tight boxes, any linear height `S(u, v) . dir`
/// on the sphere `O + r n(u, v)` has unique interior critical points where the surface normal
/// aligns with `±dir` — i.e., the six cardinal points `O ± r e_i` for the coordinate axes —
/// so every extremum over the face lies either at one of those six cardinal points, on the
/// face's boundary edges (already held by `face_bbox`), or on the face's untrimmed UV domain
/// boundary (constant-latitude arcs, constant-longitude meridian arcs, and poles) (#24861).
///
/// Checks only that finite set of analytic candidates against `face_bbox`, classifying each
/// point outside it against the face's trim and adding it only when it lies inside the face
/// (`PointClassType::Face`). Returns `Ok(true)` when `face_bbox` is complete, or `Ok(false)`
/// to fall back to [`face_directed_max`] when a required conversion or classification fails.
fn sphere_tight_box_complete(
    k: &Kernel,
    lb: &mut LazyBrep<'_>,
    f: FaceId,
    sphere: &crate::surface::sphere::Sphere,
    uv_domain: &Extent2d,
    face_zone_tol_3d: f64,
    face_bbox: &mut Extent3d,
) -> Result<bool> {
    let step_a = match ignored(sphere.convert_uv_from_nurbs_to_step(k, uv_domain.min()))? {
        Some(uv) if uv.x.is_finite() && uv.y.is_finite() => uv,
        _ => return Ok(false),
    };
    let step_b = match ignored(sphere.convert_uv_from_nurbs_to_step(k, uv_domain.max()))? {
        Some(uv) if uv.x.is_finite() && uv.y.is_finite() => uv,
        _ => return Ok(false),
    };
    let v_lo = step_a.y.min(step_b.y);
    let v_hi = step_a.y.max(step_b.y);
    let sweep_len = if sphere.base.swap_uv {
        uv_domain.y_length()
    } else {
        uv_domain.x_length()
    };
    let (u_lo, u_hi) = if (step_b.x - step_a.x).abs() <= 1e-6 && sweep_len > EFF_ZERO_SQRT {
        let dom_u = sphere.base.anal_uv_domain.u_interval();
        (dom_u.min(), dom_u.max())
    } else {
        (step_a.x.min(step_b.x), step_a.x.max(step_b.x))
    };
    if !(u_lo.is_finite() && u_hi.is_finite() && v_lo.is_finite() && v_hi.is_finite()) {
        return Ok(false);
    }

    let rx = sphere.base.position.x_axis();
    let ry = sphere.base.position.y_axis();
    let rz = sphere.base.position.z_axis();
    let r = sphere.radius();
    if !(r.is_finite() && r > 0.0) {
        return Ok(false);
    }

    let classify_and_add = |lb: &mut LazyBrep<'_>,
                            step_uv: Point2,
                            pt: Point3,
                            face_bbox: &mut Extent3d|
     -> Result<bool> {
        if !(pt.x.is_finite() && pt.y.is_finite() && pt.z.is_finite()) {
            return Ok(false);
        }
        if face_bbox.contains_point(pt, EFF_ZERO) {
            return Ok(true);
        }
        let Some(nurb_uv) = ignored(sphere.convert_uv_from_step_to_nurbs(k, step_uv))? else {
            return Ok(false);
        };
        let mut pt_class = PointClassification::new(face_zone_tol_3d);
        let options = PointClassifyOptions {
            src_zone_tol_3d: face_zone_tol_3d,
            do_boundary_intersections: false,
            use_uv_classification: true,
            ..PointClassifyOptions::default()
        };
        let classified = ignored(match lb {
            LazyBrep::Prepared(b) => {
                point_classify_prepared(k, b, f, nurb_uv, &mut pt_class, options).map_err(|e| {
                    match e {
                        SolidError::Unported { .. } => SolidError::PreparationRequired {
                            operation: OP_TIGHT,
                        },
                        e => e,
                    }
                })
            }
            _ => point_classify(k, lb.get_mut()?, f, nurb_uv, &mut pt_class, options),
        })?
        .is_some();
        if !classified {
            return Ok(false);
        }
        if pt_class.point_class() == PointClassType::Face {
            face_bbox.add_point(pt);
        }
        Ok(true)
    };

    let wrap_u = |raw: f64| -> Option<f64> {
        let mut deg = u_lo + (raw - u_lo).rem_euclid(360.0);
        if deg >= u_lo + 360.0 - 1e-9 {
            deg -= 360.0;
        }
        (deg >= u_lo - 1e-9 && deg <= u_hi + 1e-9).then(|| deg.max(u_lo).min(u_hi))
    };

    // 1. Interior critical points: the six cardinal points O ± r e_i where the outward radial
    // unit vector aligns with ±x, ±y, ±z.
    let u_mid = 0.5 * (u_lo + u_hi);
    for dir in [Vec3::X, -Vec3::X, Vec3::Y, -Vec3::Y, Vec3::Z, -Vec3::Z] {
        let dx = rx.dot(dir);
        let dy = ry.dot(dir);
        let dz = rz.dot(dir);
        let v_deg = det::asin(dz.clamp(-1.0, 1.0)).to_degrees();
        if v_deg < v_lo - 1e-9 || v_deg > v_hi + 1e-9 {
            continue;
        }
        let Some(u_deg) = (if dx * dx + dy * dy > EFF_ZERO_SQ {
            wrap_u(det::atan2(dy, dx).to_degrees())
        } else {
            Some(u_mid)
        }) else {
            continue;
        };
        let step_uv = Point2::new(u_deg, v_deg.max(v_lo).min(v_hi));
        let Some(pt) = ignored(sphere.evaluate_step_point(step_uv))? else {
            return Ok(false);
        };
        if !classify_and_add(lb, step_uv, pt, face_bbox)? {
            return Ok(false);
        }
    }

    // 2. Untrimmed UV domain boundary candidates: constant-latitude arcs at v_lo, v_hi (when
    // not collapsed to a pole), constant-longitude meridian arcs at u_lo, u_hi (when open in
    // U), and the poles when inside [v_lo, v_hi].
    let axes = [Vec3::X, Vec3::Y, Vec3::Z];
    let mut lat_u = Vec::new();
    lat_u.push(u_lo);
    lat_u.push(u_hi);
    for dir in axes {
        let a = rx.dot(dir);
        let b = ry.dot(dir);
        if a * a + b * b > 0.0 {
            let base = det::atan2(b, a).to_degrees();
            for shift in [0.0, 180.0] {
                if let Some(deg) = wrap_u(base + shift) {
                    lat_u.push(deg);
                }
            }
        }
    }
    for v in [v_lo, v_hi] {
        if v.abs() >= 90.0 - 1e-9 {
            let step_uv = Point2::new(u_mid, v.max(v_lo).min(v_hi));
            let Some(pt) = ignored(sphere.evaluate_step_point(step_uv))? else {
                return Ok(false);
            };
            if !classify_and_add(lb, step_uv, pt, face_bbox)? {
                return Ok(false);
            }
        } else {
            for &u in &lat_u {
                let step_uv = Point2::new(u, v);
                let Some(pt) = ignored(sphere.evaluate_step_point(step_uv))? else {
                    return Ok(false);
                };
                if !classify_and_add(lb, step_uv, pt, face_bbox)? {
                    return Ok(false);
                }
            }
        }
    }

    if u_hi - u_lo < 360.0 - 1e-6 {
        for u in [u_lo, u_hi] {
            let u_rad = u * (PI / 180.0);
            let eu = det::cos(u_rad) * rx + det::sin(u_rad) * ry;
            let mut mer_v = Vec::new();
            mer_v.push(v_lo);
            mer_v.push(v_hi);
            for dir in axes {
                let a = eu.dot(dir);
                let b = rz.dot(dir);
                if a * a + b * b > 0.0 {
                    let base = det::atan2(b, a).to_degrees();
                    for shift in [0.0, 180.0] {
                        let deg = (base + shift + 180.0).rem_euclid(360.0) - 180.0;
                        if deg >= v_lo - 1e-9 && deg <= v_hi + 1e-9 {
                            mer_v.push(deg.max(v_lo).min(v_hi));
                        }
                    }
                }
            }
            for v in mer_v {
                let step_uv = Point2::new(u, v);
                let Some(pt) = ignored(sphere.evaluate_step_point(step_uv))? else {
                    return Ok(false);
                };
                if !classify_and_add(lb, step_uv, pt, face_bbox)? {
                    return Ok(false);
                }
            }
        }
    }

    Ok(true)
}

/// `SmSurfaceEval::Pos()`: the position, also when the evaluation failed (then what
/// the failed evaluation wrote).
fn eval_pos(eval: &mut SurfaceEval<'_>) -> Result<Point3> {
    match eval.pos() {
        Ok(p) => Ok(p),
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Err(_) => Ok(eval
            .values()
            .first()
            .and_then(|r| r.first())
            .copied()
            .unwrap_or(Vec3::UNDEF)),
    }
}

// ---- WR-588 (#1799): the trimmed face's own extremes (`sm_FaceDirectedMax`) -------------------

/// The most cells [`face_directed_max`] divides a face's domain into
/// (`sm_lFaceExtremeMaxCells`). A cell left undecided past it counts with its own greatest
/// value, so the box is never smaller than the face.
const FACE_EXTREME_MAX_CELLS: usize = 4096;

/// How deep [`face_directed_max`] divides a cell (`sm_lFaceExtremeMaxDepth`), each way. A
/// cell left undecided at this depth counts with its own greatest value.
const FACE_EXTREME_MAX_DEPTH: u32 = 16;

/// How near a cell's side a knot may lie and still divide it
/// (`sm_dFaceExtremeKnotSnap`): `CopySubPatch` snaps a requested side onto a knot within
/// this distance, so a part nearer than that is no cell of its own.
const FACE_EXTREME_KNOT_SNAP: f64 = 1.0e-08;

/// The knot strictly inside `[lo, hi]` (by more than [`FACE_EXTREME_KNOT_SNAP`]) nearest
/// its middle, the first such in `knots` on a tie (`sm_CellDivision`, WR-651,
/// tangency-labs/smlib@326de73); `None` when the cell lies within one knot span that way.
/// Divided at knots, a cell comes to lie within one knot span, as [`cell_rises`] asks of
/// a rational patch; halved at middles alone, a cell over a knot off the dyadic points of
/// the domain (a screw surface's at every eighth of a turn) never does.
fn cell_division_knot(knots: &[f64], lo: f64, hi: f64) -> Option<f64> {
    let mid = 0.5 * (lo + hi);
    let mut at: Option<(f64, f64)> = None;
    for &knot in knots {
        if knot > lo + FACE_EXTREME_KNOT_SNAP
            && knot < hi - FACE_EXTREME_KNOT_SNAP
            && at.is_none_or(|(_, off)| (knot - mid).abs() < off)
        {
            at = Some((knot, (knot - mid).abs()));
        }
    }
    at.map(|(knot, _)| knot)
}

/// Where [`face_directed_max`] divides an undecided cell: each way at the knot inside it
/// nearest its middle ([`cell_division_knot`]). A way the cell lies within one knot span
/// is left whole while the other way still has a knot inside the cell, and both ways are
/// halved at their middles once neither has (not the fork's, which halves a way with no
/// knot inside at once: #14460). Until a cell lies within one span each way the
/// monotone test of a rational patch cannot decide it, so halving the way it already
/// lies within one span only multiplies the cells along a trim: a thread's screw wall,
/// a knot every eighth of a turn along u and one span across v, came to as many cells as
/// it has spans along u, each solved twice. Returns the u and v of the division, `None`
/// for a way left whole.
fn cell_division(knots_u: &[f64], knots_v: &[f64], cell: &Extent2d) -> (Option<f64>, Option<f64>) {
    let (u0, v0, u1, v1) = (cell.min().x, cell.min().y, cell.max().x, cell.max().y);
    match (
        cell_division_knot(knots_u, u0, u1),
        cell_division_knot(knots_v, v0, v1),
    ) {
        (None, None) => (Some(0.5 * (u0 + u1)), Some(0.5 * (v0 + v1))),
        at => at,
    }
}

/// Whether `x` is above zero, false for NaN (the negation of `x > 0`, without the lint).
fn is_positive(x: f64) -> bool {
    x > 0.0
}

/// The greatest `S . dir` over `cell` of the face's surface, and whether a point taking
/// it lies in the face (`sm_CellDirectedMax`).
struct CellDirectedMax {
    /// The greatest value (`-BIG_DOUBLE` without a solution).
    top: f64,
    /// Whether the point taking it is inside the face.
    in_face: bool,
    /// Whether the solver gave a solution.
    found: bool,
    /// The greatest value at a point inside the face (`-BIG_DOUBLE` without one): a value
    /// the face takes (#13753).
    face_top: f64,
    /// Whether every solution was classified, and outside the face (`SM_PC_UNKNOWN`):
    /// none on its boundary, none left unclassified (#13753).
    outside: bool,
}

/// `sm_CellDirectedMax`: `GlobalPointSolve(SM_SO_3D_SIGNED_DIRECTED_MAXIMIZE)` over `cell`
/// (the solver's solutions within its tolerance of the greatest, each classified; only
/// points inside the face, `SM_PC_FACE`, count, as the fork's tangency-labs/smlib@95bf434). Status handling as upstream's tight box: a failed solve gives no solutions and a
/// failed classification keeps the point as classified.
fn cell_directed_max(
    k: &Kernel,
    lb: &mut LazyBrep<'_>,
    f: FaceId,
    surface: &Surface,
    solve_on: &Surface,
    face_zone_tol_3d: f64,
    cell: &Extent2d,
    dir: Vec3,
    mut visit_inside: impl FnMut(Point3),
) -> Result<CellDirectedMax> {
    // A blend's net is a seed, never its definition. Restrict only that seed to
    // the cell: repeatedly reading a whole closed blend's net also repeatedly
    // starts exact solves beside the trim instead of in the current cell (#18809).
    let seed = if matches!(solve_on.kind(), SurfaceKind::ProceduralBlend(_)) {
        cell_patch(k, solve_on, cell)?
    } else {
        None
    };
    let net = seed.as_ref().map_or_else(
        || {
            solve_on
                .number_control_points(k, SurfParamType::U)
                .saturating_mul(solve_on.number_control_points(k, SurfParamType::V))
        },
        |net| {
            net.number_control_points(SurfParamType::U)
                .saturating_mul(net.number_control_points(SurfParamType::V))
        },
    );
    k.work_counters
        .add_face_extreme_control_points(u64::try_from(net).unwrap_or(u64::MAX));
    let starts = || {
        if let Some(seed) = &seed {
            let solutions = SurfPtGlobalSolver::new(
                k,
                solve_on,
                cell,
                SolverOperation::Signed3dDirectedMaximize,
                dir,
                EFF_ZERO_SQRT,
                None,
                SolutionRequested::All,
            )?
            .with_seed_net(seed)
            .solve(
                k,
                Some(OperandObject::Surface(0, solve_on.stand_in_key_domain(k)?)),
            )?;
            Ok(solutions.as_slice().iter().map(|s| s.start).collect())
        } else {
            global_point_solve_starts(
                k,
                solve_on,
                cell,
                SolverOperation::Signed3dDirectedMaximize,
                dir,
                EFF_ZERO_SQRT,
                SolutionRequested::All,
            )
        }
    };
    let solutions = ignored(starts())?.unwrap_or_default();
    let mut out = CellDirectedMax {
        top: -crate::math::BIG_DOUBLE,
        in_face: false,
        found: !solutions.is_empty(),
        face_top: -crate::math::BIG_DOUBLE,
        outside: !solutions.is_empty(),
    };
    let mut in_face_top = -crate::math::BIG_DOUBLE;
    let mut pt_class = PointClassification::new(face_zone_tol_3d);
    for sol in &solutions {
        let uv = Point2::new(
            sol.parameters.first().copied().unwrap_or(0.0),
            sol.parameters.get(1).copied().unwrap_or(0.0),
        );
        let mut eval = SurfaceEval::with_uv(k, Some(surface), uv.x, uv.y);
        let pos = eval_pos(&mut eval)?;
        let value = pos.x * dir.x + pos.y * dir.y + pos.z * dir.z;
        out.top = out.top.max(value);
        let options = PointClassifyOptions {
            src_zone_tol_3d: face_zone_tol_3d,
            do_boundary_intersections: false,
            use_uv_classification: true,
            ..PointClassifyOptions::default()
        };
        let classified = ignored(match lb {
            // read only: a classification that would make a UV trim curve or build a
            // trim cache's tree asks for the B-rep to be prepared
            LazyBrep::Prepared(b) => point_classify_prepared(k, b, f, uv, &mut pt_class, options)
                .map_err(|e| match e {
                    SolidError::Unported { .. } => SolidError::PreparationRequired {
                        operation: OP_TIGHT,
                    },
                    e => e,
                }),
            _ => point_classify(k, lb.get_mut()?, f, uv, &mut pt_class, options),
        })?
        .is_some();
        out.outside =
            out.outside && classified && pt_class.point_class() == PointClassType::Unknown;
        // Inside the face only (`SM_PC_FACE`, tangency-labs/smlib@95bf434). A point on an
        // edge or a vertex lies within the face's zone tolerance of its boundary, inside or
        // out: where the surface runs on past the boundary it is up to that tolerance
        // outside the face (a box's rounded corner octant boxed to 1.0000243 where it ends
        // at 1). The boundary's own extremes come from the edges' tight boxes.
        if pt_class.point_class() == PointClassType::Face {
            in_face_top = in_face_top.max(value);
            if classified {
                visit_inside(pos);
            }
        }
    }
    // Every solution takes the greatest value to the solver's tolerance.
    out.in_face = out.found && in_face_top >= out.top - EFF_ZERO_SQRT;
    if out.in_face {
        out.top = out.top.max(in_face_top);
    }
    out.face_top = in_face_top;
    Ok(out)
}

/// `C(n, k)` as upstream's loop computes it (`k <= n`).
fn binomial(n: usize, k: usize) -> f64 {
    let mut c = 1.0;
    for t in 1..=k {
        c = c * (n - k + t) as f64 / t as f64;
    }
    c
}

/// The control net of a patch, as `sm_CellMonotone` reads it: `S . dir` of each control
/// point and its weight (`i` along u, `j` along v, at `i * nv + j`).
struct MonotoneNet<'a> {
    nu: usize,
    nv: usize,
    points: &'a [Point3],
    weights: &'a [f64],
    rational: bool,
    dir: Vec3,
    /// How far a control point may lie from its exact place ([`sub_patch_rounding`]);
    /// `None` where that is not told.
    rounding: Option<f64>,
}

impl MonotoneNet<'_> {
    fn value(&self, i: usize, j: usize) -> Option<f64> {
        self.points
            .get(i * self.nv + j)
            .map(|p| p.x * self.dir.x + p.y * self.dir.y + p.z * self.dir.z)
    }

    fn weight(&self, i: usize, j: usize) -> Option<f64> {
        if self.rational {
            self.weights.get(i * self.nv + j).copied()
        } else {
            Some(1.0)
        }
    }
}

/// Whether the control values of `net` rise (`sign` 1) or fall (`sign` -1) from each index
/// along the patch to the next, at every index across it (`sm_CellMonotone`'s `rises`):
/// along v when `along_v`, else along u. A rational net's coefficients are the Bezier of
/// the sign of the isocurve's difference, computed exactly from `B_i B_k`. `None` when a
/// control value is missing.
///
/// Not the fork's (#43949): the values rise as well when each row but the last lies no more
/// than [`level_slack`] below the one before it, and the last lies clearly above. Where the
/// surface touches a plane across `dir` along the side the values rise from (the highest
/// circle of a ring, seen downward), its partial there is 0, and at any size of the cell the
/// first two rows are level. An isocurve's last control value is then still its greatest, and
/// on the way there it falls by no more than those rows' slack.
fn rises(net: &MonotoneNet<'_>, along_v: bool, sign: f64) -> Option<bool> {
    let (along, across) = if along_v {
        (net.nv, net.nu)
    } else {
        (net.nu, net.nv)
    };
    // The control value and weight at (index across, index along).
    let c = |a: usize, t: usize| {
        if along_v {
            net.value(a, t)
        } else {
            net.value(t, a)
        }
    };
    let w = |a: usize, t: usize| {
        if along_v {
            net.weight(a, t)
        } else {
            net.weight(t, a)
        }
    };
    let steps = along.saturating_sub(1);
    let slack = level_slack(net.rounding, steps);
    let (mut strict, mut level) = (true, slack.is_some());
    for step in 0..steps {
        // (from the side the values rise from)
        let t = if sign > 0.0 { step } else { steps - 1 - step };
        // More than the rows before can have fallen, and than the rounding of them all.
        let clear = if step + 1 == steps {
            2.0 * steps as f64
        } else {
            -1.0
        };
        let mut row = |d: f64, weight: f64| {
            strict = strict && is_positive(d);
            // (a product that is infinite, or so small that its slack can lose digits, tells no
            // level row)
            let whole = weight.is_finite() && weight * f64::EPSILON >= f64::MIN_POSITIVE;
            level = level && whole && slack.is_some_and(|slack| d >= clear * slack * weight);
        };
        if net.rational {
            let p = across.saturating_sub(1);
            for m in 0..=2 * p {
                let (mut coefficient, mut weight) = (0.0, 0.0);
                for i in m.saturating_sub(p)..=m.min(p) {
                    let k = m - i;
                    let ww = binomial(p, i) * binomial(p, k) * w(i, t + 1)? * w(k, t)?;
                    coefficient += ww * (c(i, t + 1)? - c(k, t)?);
                    weight += ww;
                }
                row(sign * coefficient, weight);
            }
        } else {
            for a in 0..across {
                row(sign * (c(a, t + 1)? - c(a, t)?), 1.0);
            }
        }
        if !strict && !level {
            return Some(false);
        }
    }
    Some(true)
}

/// How far a row of control values may lie below the one before it and be level with it
/// ([`rises`]), of a net whose control points lie within `rounding` of their exact places:
/// that of the two rows, and as much again for the sum of their products. `None` where
/// `steps` such rows could fall by more than [`EFF_ZERO_SQRT`], as far as the search leaves
/// a cell above the best value (its 1.).
fn level_slack(rounding: Option<f64>, steps: usize) -> Option<f64> {
    let slack = 4.0 * rounding?;
    (slack * steps as f64 <= EFF_ZERO_SQRT).then_some(slack)
}

/// The ways (#16356: [`Rise`]) `S . dir` is monotone along u, or along v, over all of `cell`
/// of the surface's B-spline base, so that no point inside the cell is a local extreme of it
/// (`sm_CellMonotone`), from the exact subpatch over the cell. The base is what
/// `SmBSplineSurface` `IsKindOf` names: the B-spline itself, or the B-spline part of a plane,
/// surface of revolution or extrusion, cone, sphere or torus (as [`surface_is_planar`]
/// picks it). A polynomial patch: its control values rise row to row entry by entry, and
/// a B-spline whose control values rise rises. A rational patch of one Bezier span (several
/// spans are not decided here): the isocurve's control values rise, the sign of their
/// differences being a Bezier in the other parameter. Empty when it cannot be told (a
/// surface kind with no B-spline base, a subpatch short of the cell, a weight not positive).
///
/// `rounding` is the base's [`sub_patch_rounding`], `None` where it has none.
fn cell_rises(
    k: &Kernel,
    surface: &Surface,
    cell: &Extent2d,
    dir: Vec3,
    rounding: Option<f64>,
) -> Result<Vec<Rise>> {
    match cell_patch(k, surface, cell)? {
        Some(patch) => Ok(patch_rises(&patch, dir, rounding)),
        None => Ok(Vec::new()),
    }
}

/// The exact subpatch of the surface's B-spline base over `cell` (`CopySubPatch`), as
/// [`cell_rises`] reads it: `None` for a surface kind with no B-spline base, or a
/// subpatch short of the cell (`CopySubPatch` snaps to knots).
fn cell_patch(k: &Kernel, surface: &Surface, cell: &Extent2d) -> Result<Option<BSplineSurface>> {
    let Some(base) = patch_base(k, surface)? else {
        return Ok(None);
    };
    // A B-spline surface's evaluation (`Evaluate`) clamps a parameter past its natural
    // domain onto it, unless the surface is in power-basis form or evaluates out of bounds
    // (`b_spline_surface_n_lib`'s `evaluate_impl`). When it clamps, the surface has no point
    // past its domain: the face's points in `cell` are the surface's over `cell`
    // intersected with that domain. That rectangle is what CopySubPatch extracts (it
    // takes the same intersection), so it is the cell the patch must cover. It is exact
    // (min/max, no tolerance). A face's domain can overhang its surface's: WR-660's swept
    // cap has a face domain from u -2.6100000000000123 on a surface whose domain starts at
    // -2.610000000000012, and comparing the patch with the raw cell refused every cell on
    // that side. Any other surface (an extrapolating B-spline, or a kind evaluated other
    // than through its base) keeps the raw cell, which a patch short of it does not decide.
    // A cell disjoint from the domain has no subpatch (as before: CopySubPatch fails).
    let clamps = matches!(surface.kind(), SurfaceKind::BSpline(_))
        && base.form() != BSplineSurfaceForm::Polynomial
        && !base.is_out_of_bounds_enabled();
    let cell = if clamps {
        let Ok(inside) = base.natural_uv_domain().intersect(cell) else {
            return Ok(None);
        };
        inside
    } else {
        *cell
    };
    let cell = &cell;
    // CopySubPatch snaps to knots: a patch short of the cell says nothing about the rest.
    let Ok(patch) = base.copy_sub_patch(cell) else {
        return Ok(None);
    };
    let patch_domain = patch.natural_uv_domain();
    if patch_domain.min().x > cell.min().x
        || patch_domain.min().y > cell.min().y
        || patch_domain.max().x < cell.max().x
        || patch_domain.max().y < cell.max().y
    {
        return Ok(None);
    }
    Ok(Some(patch))
}

/// The B-spline base whose subpatches [`cell_patch`] takes (what `SmBSplineSurface`
/// `IsKindOf` names), `None` for a surface kind with none.
fn patch_base<'s>(k: &Kernel, surface: &'s Surface) -> Result<Option<&'s BSplineSurface>> {
    Ok(Some(match surface.kind_with_nurb(k)? {
        SurfaceKind::BSpline(bs) => bs,
        SurfaceKind::Plane(p) => p.base(),
        SurfaceKind::SurfOfRevolution(r) => r.base(),
        SurfaceKind::SurfOfExtrusion(r) => r.base(),
        SurfaceKind::Cone(c) => c.rev().base(),
        SurfaceKind::Sphere(s) => s.base().base(),
        SurfaceKind::Torus(s) => s.base().base(),
        // (IsKindOf(SmBSplineSurface_TYPE): the fork's SmProceduralBlend, its net's patch)
        SurfaceKind::ProceduralBlend(pb) => pb.net(),
        // (the fork's SmBallPatch is an SmBSplineSurface too: its net)
        SurfaceKind::BallPatch(pb) => pb.net(),
        _ => return Ok(None),
    }))
}

/// How far, along a unit direction, a control point of a subpatch [`cell_patch`] takes
/// of `base` may lie from the exact subpatch's, so that [`patch_hull_max`] plus it bounds
/// the base surface over the cell although the subpatch was computed in floating point.
/// `M` is the largest coordinate of the base's Euclidean control points, `W` and `w` its
/// largest and smallest weights, `u` the unit roundoff, in Higham's standard model.
/// - Each point of the subpatch comes from at most `n = 2 (p + q)` knot insertions (`p` at
///   each end of the cell along u, `q` along v: `N_SrfExtractPatch`). Each insertion is
///   `alf P1 + (1 - alf) P0` of homogeneous points no larger than `W M` (a convex
///   combination does not grow them), with `alf = (t - a) / (b - a)`: `alf` carries
///   `gamma(3)` (two differences, one division), `1 - alf` that plus one rounding, and the
///   two products and the sum two more, so one insertion adds at most
///   `(3 alf + 3 alf + (1 - alf) + 2) u W M <= 9 u W M`; `n` of them `gamma(9n) W M`. The
///   weight likewise, at most `W` and at least `w`.
/// - Dividing back to the Euclidean point:
///   `|ΔP| <= (gamma(9n) W M + M gamma(9n) W) / (w (1 - gamma(9n))) + u M`.
/// - The dot product with a unit `dir` (3 products, 2 sums) adds `gamma(5) M`; for the unit
///   axis directions the tight box passes it is exact.
///
/// `3 gamma(9n + 5) M W / w` holds all three. `None` when it is not finite (no net, a weight
/// not positive, a NaN, an overflow).
fn sub_patch_rounding(base: &BSplineSurface) -> Option<f64> {
    let net = base.control_point_net().ok()?;
    let mut largest = 0.0_f64;
    for p in &net.points {
        for c in [p.x, p.y, p.z] {
            if c.is_nan() {
                return None;
            }
            largest = largest.max(c.abs());
        }
    }
    let ratio = if net.weights.is_empty() {
        1.0
    } else {
        let (mut least, mut most) = (f64::INFINITY, 0.0_f64);
        for &w in &net.weights {
            if !is_positive(w) {
                return None;
            }
            least = least.min(w);
            most = most.max(w);
        }
        most / least
    };
    let insertions = 2 * (base.degree(SurfParamType::U) + base.degree(SurfParamType::V));
    let rounding = 3.0 * gamma(insertions.saturating_mul(9).saturating_add(5)) * largest * ratio;
    rounding.is_finite().then_some(rounding)
}

/// A way `S . dir` rises over a cell (#16356): along v (`along_v`) or along u, toward the
/// cell's greater side (`up`) or its lesser.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Rise {
    along_v: bool,
    up: bool,
}

/// [`cell_rises`] of the subpatch over the cell ([`cell_patch`]): every way its control
/// values rise ([`rises`]), none when they rise no way or it cannot be told (no net, a weight
/// not positive, a rational patch of several spans).
fn patch_rises(patch: &BSplineSurface, dir: Vec3, rounding: Option<f64>) -> Vec<Rise> {
    let Ok(control) = patch.control_point_net() else {
        return Vec::new();
    };
    let (nu, nv) = (control.u_count, control.v_count);
    if nu < 2 || nv < 2 || control.points.len() != nu * nv {
        return Vec::new();
    }
    let mut rational = false;
    if !control.weights.is_empty() {
        if control.weights.len() != control.points.len() {
            return Vec::new();
        }
        let Some(&w0) = control.weights.first() else {
            return Vec::new();
        };
        for &w in &control.weights {
            if w.is_nan() || w <= 0.0 {
                return Vec::new();
            }
            rational = rational || w != w0;
        }
    }
    if rational
        && (nu != patch.degree(SurfParamType::U) + 1 || nv != patch.degree(SurfParamType::V) + 1)
    {
        return Vec::new();
    }
    let net = MonotoneNet {
        nu,
        nv,
        points: &control.points,
        weights: &control.weights,
        rational,
        dir,
        rounding,
    };
    [(true, true), (true, false), (false, true), (false, false)]
        .into_iter()
        .map(|(along_v, up)| Rise { along_v, up })
        .filter(|r| rises(&net, r.along_v, if r.up { 1.0 } else { -1.0 }).unwrap_or(false))
        .collect()
}

/// The greatest `P . dir` of the control points of `patch`, which bounds `S . dir` over
/// all of it (each point of a B-spline with positive weights is a convex combination of
/// its control points); `None` when it cannot be told (no net, a weight not positive).
fn patch_hull_max(patch: &BSplineSurface, dir: Vec3) -> Option<f64> {
    let control = patch.control_point_net().ok()?;
    if !control.weights.is_empty()
        && (control.weights.len() != control.points.len()
            || control.weights.iter().any(|w| !is_positive(*w)))
    {
        return None;
    }
    let mut hull: Option<f64> = None;
    for p in &control.points {
        let value = p.x * dir.x + p.y * dir.y + p.z * dir.z;
        if value.is_nan() {
            return None;
        }
        hull = Some(hull.map_or(value, |h| h.max(value)));
    }
    hull
}

/// Whether the control values `P . dir` of `patch` are level along v (`along_v`) or along
/// u, to [`EFF_ZERO_SQRT`], at every index across (#13753): then `S . dir` is level that
/// way too (with positive weights each isocurve's value is a convex combination of level
/// values), and halving the patch that way leaves each half's hull where it was. `false`
/// when it cannot be told (no net, a NaN).
fn patch_level_along(patch: &BSplineSurface, dir: Vec3, along_v: bool) -> bool {
    let Ok(control) = patch.control_point_net() else {
        return false;
    };
    let (nu, nv) = (control.u_count, control.v_count);
    if nu == 0 || nv == 0 || control.points.len() != nu * nv {
        return false;
    }
    let value = |p: &Point3| p.x * dir.x + p.y * dir.y + p.z * dir.z;
    let (across, along) = if along_v { (nu, nv) } else { (nv, nu) };
    (0..across).all(|a| {
        let mut values = (0..along).filter_map(|t| {
            let (i, j) = if along_v { (a, t) } else { (t, a) };
            control.points.get(i * nv + j).map(value)
        });
        let Some(first) = values.next() else {
            return false;
        };
        let (mut lo, mut hi) = (first, first);
        for v in values {
            if v.is_nan() {
                return false;
            }
            lo = lo.min(v);
            hi = hi.max(v);
        }
        hi - lo <= EFF_ZERO_SQRT
    })
}

/// The face's B-spline surface over `cell` alone: its exact subpatch there
/// ([`cell_patch`]), owned by the same face with the same zone tolerance, so a solve over
/// the cell starts from the cell's own control net (the control-net guesses of the
/// global solve read every control point of the surface it is given, the whole net for
/// a cell of a few spans) and takes the same tolerances.
fn cell_sub_surface(surface: &Surface, patch: BSplineSurface) -> Surface {
    let mut sub = Surface::from(patch);
    sub.set_owner(surface.owner());
    sub.set_owner_zone_tol_3d(surface.owner_zone_tol_3d());
    sub
}

/// A box holding the plane's points over `domain`, both as [`Plane::evaluate_point`]
/// computes them and as they are exactly: `O + u su X + v sv Y` at the parameter clamped to
/// the analytic domain (unless out-of-bounds evaluation is on). The clamp is monotone in
/// each parameter, so the clamped domain is the rectangle of the clamped corners, and the
/// plane is affine, so its exact extremes lie at those four corners. Per coordinate `c`,
/// with `m = |O_c| + U |su| |X_c| + V |sv| |Y_c|` (`U`, `V` the largest clamped
/// `|u|`, `|v|`), the evaluation (two products and two sums per coordinate) is within
/// `gamma(4) m` of the exact point (Higham's standard model), so every computed corner is
/// within `E = gamma(6) m` (which also absorbs the rounding of `m` itself) of the exact
/// one, and every computed point within `E` of an exact point: the corners' values widened
/// by `2E` hold both, and a third `E` holds the rounding of the widening sums. `None` when
/// a bound is not finite.
fn plane_evaluation_box(plane: &Plane, domain: &Extent2d) -> Option<Extent3d> {
    let analytic = plane.step_uv_domain();
    let clamp = |uv: Point2| {
        if !plane.is_out_of_bounds_enabled() && !analytic.contains_point(uv, 0.0) {
            analytic.clamp_point(uv)
        } else {
            uv
        }
    };
    let (lo, hi) = (clamp(domain.min()), clamp(domain.max()));
    let corners = [lo, Point2::new(hi.x, lo.y), Point2::new(lo.x, hi.y), hi];
    let position = plane.position();
    let (o, x, y) = (position.origin(), position.x_axis(), position.y_axis());
    let scale = plane.uv_scale();
    let su = lo.x.abs().max(hi.x.abs()) * scale.x.abs();
    let sv = lo.y.abs().max(hi.y.abs()) * scale.y.abs();
    let widen =
        |oc: f64, xc: f64, yc: f64| 3.0 * gamma(6) * (oc.abs() + su * xc.abs() + sv * yc.abs());
    let reach = Vec3::new(
        widen(o.x, x.x, y.x),
        widen(o.y, x.y, y.y),
        widen(o.z, x.z, y.z),
    );
    let mut min = plane.evaluate_point(lo);
    let mut max = min;
    for uv in corners {
        let p = plane.evaluate_point(uv);
        min = Point3::new(min.x.min(p.x), min.y.min(p.y), min.z.min(p.z));
        max = Point3::new(max.x.max(p.x), max.y.max(p.y), max.z.max(p.z));
    }
    let (min, max) = (min - reach, max + reach);
    let finite = [min.x, min.y, min.z, max.x, max.y, max.z]
        .iter()
        .all(|c| c.is_finite());
    finite.then(|| Extent3d::from_points(min, max))
}

/// The greatest `S . dir` the surface's loose box over `cell` allows.
fn loose_top(
    k: &Kernel,
    lb: &LazyBrep<'_>,
    f: FaceId,
    surface: &Surface,
    cell: &Extent2d,
    dir: Vec3,
) -> Result<f64> {
    let loose = surface_bounding_box(k, lb.get(), f, surface, cell)?;
    let (lo, hi) = (loose.min(), loose.max());
    Ok((lo.x * dir.x).max(hi.x * dir.x)
        + (lo.y * dir.y).max(hi.y * dir.y)
        + (lo.z * dir.z).max(hi.z * dir.z))
}

/// A bound on `S . dir` over a cell [`face_directed_max`] leaves at its limits (#13753; any
/// cell there, #21660):
/// its subpatch's control-point hull (`hull`, from [`patch_hull_max`]) raised by the
/// subpatch's rounding ([`sub_patch_rounding`]) and, for a procedural blend, by its net's
/// certified distance from its definition; without a subpatch, or when that rounding
/// has no finite bound (a weight not positive, a NaN or an overflow anywhere in the base's
/// net), the surface's loose box over the cell ([`loose_top`]), the bound the search
/// already takes for an unsolved cell without a subpatch.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] when the loose box is not finite either, or the base's net
/// holds a NaN or an infinite point or weight: then no bound on the cell exists to name,
/// and a box that may not hold the face is refused rather than returned. The net test is
/// of the whole net, so it refuses even when the bad point has no support on the face's
/// domain (a multi-span patch with the face on another span): such a net is invalid
/// anyway. Those of [`loose_top`].
fn unsolved_cell_top(
    k: &Kernel,
    lb: &LazyBrep<'_>,
    f: FaceId,
    surface: &Surface,
    cell: &Extent2d,
    hull: Option<f64>,
    dir: Vec3,
) -> Result<f64> {
    // A procedural blend's base is its net, which lies within the definition's certified
    // bound of the surface (`|B - S| <= bound`); its evaluation answers from the
    // definition where the net does not, so the net's hull bounds S raised by that bound.
    let net_gap = match surface.kind() {
        SurfaceKind::ProceduralBlend(pb) => pb.def.bound,
        _ => 0.0,
    };
    let rounded = match hull {
        Some(hull) => patch_base(k, surface)?
            .and_then(sub_patch_rounding)
            .map(|rounding| hull + rounding + net_gap)
            .filter(|top| top.is_finite()),
        None => None,
    };
    if let Some(top) = rounded {
        return Ok(top);
    }
    // A NaN in the base's net is no point anywhere: the surface is NaN wherever its basis
    // function is not zero, which the loose box's min and max pass over, so a finite
    // loose box would be a box of the other control points, not of the surface.
    // An infinite weight is no point either (`w x / w` is NaN or zero), and an infinite
    // point has no finite bound.
    let bad_net = patch_base(k, surface)?
        .and_then(|base| base.control_point_net().ok())
        .is_some_and(|net| {
            net.points
                .iter()
                .any(|p| !(p.x.is_finite() && p.y.is_finite() && p.z.is_finite()))
                || net.weights.iter().any(|w| !w.is_finite())
        });
    let loose = loose_top(k, lb, f, surface, cell, dir)?;
    if loose.is_finite() && !bad_net {
        Ok(loose)
    } else {
        Err(SolidError::invalid_input(
            OP_TIGHT,
            "a face cell the tight box cannot solve (one left at the search's limits, or a face without edge boxes) has no finite bound",
        ))
    }
}

/// The box `[u0, u1, v0, v1]` of the trim curves' boxes (`trims`, from
/// [`crate::query::contact::trim_boxes`]) within `uv_domain`: on a surface open both ways the
/// face is the region its loops enclose, which lies within their box. `uv_domain` when there
/// is no trim box, one not finite, or no overlap with the domain.
fn trims_domain(trims: &[[f64; 4]], uv_domain: &Extent2d) -> Extent2d {
    if !trims.iter().flatten().all(|x| x.is_finite()) {
        return *uv_domain;
    }
    let Some((first, rest)) = trims.split_first() else {
        return *uv_domain;
    };
    let b = rest.iter().fold(*first, |b, t| {
        [
            b[0].min(t[0]),
            b[1].max(t[1]),
            b[2].min(t[2]),
            b[3].max(t[3]),
        ]
    });
    uv_domain
        .intersect(&Extent2d::from_bounds(b[0], b[2], b[1], b[3]))
        .unwrap_or(*uv_domain)
}

/// Whether `cell` lies wholly outside the face: no trim curve's box (`trims`) meets it, so no
/// trim curve crosses it and the face holds all of the cell or none of it, and its middle
/// classifies outside the face (as [`crate::query::contact`] proves a piece off its face).
/// A classification that fails decides nothing.
fn cell_outside_face(
    k: &Kernel,
    lb: &mut LazyBrep<'_>,
    f: FaceId,
    trims: &[[f64; 4]],
    cell: &Extent2d,
    face_zone_tol_3d: f64,
) -> Result<bool> {
    if !clear_of_trims(trims, cell) {
        return Ok(false);
    }
    let (u0, v0, u1, v1) = (cell.min().x, cell.min().y, cell.max().x, cell.max().y);
    let middle = Point2::new(0.5 * (u0 + u1), 0.5 * (v0 + v1));
    Ok(classify_uv(k, lb, f, middle, face_zone_tol_3d)? == Some(PointClassType::Unknown))
}

/// Whether no trim curve's box (`trims`) meets `cell` (which may be a line, a side's piece),
/// so that no trim curve crosses it: the face holds all of it or none.
fn clear_of_trims(trims: &[[f64; 4]], cell: &Extent2d) -> bool {
    let (u0, v0, u1, v1) = (cell.min().x, cell.min().y, cell.max().x, cell.max().y);
    // (written to prove clearance: a NaN meets the cell, and no trim box proves nothing)
    let clear = |t: &[f64; 4]| t[1] < u0 || t[0] > u1 || t[3] < v0 || t[2] > v1;
    let finite = trims.iter().flatten().all(|x| x.is_finite());
    !trims.is_empty() && finite && trims.iter().all(clear)
}

/// How the point at `uv` of the face's surface classifies against the face
/// (`PointClassType::Unknown` outside it), as [`cell_directed_max`] classifies its
/// solutions; `None` when the classification fails, which decides nothing.
pub(crate) fn classify_uv(
    k: &Kernel,
    lb: &mut LazyBrep<'_>,
    f: FaceId,
    uv: Point2,
    face_zone_tol_3d: f64,
) -> Result<Option<PointClassType>> {
    let mut pt_class = PointClassification::new(face_zone_tol_3d);
    let options = PointClassifyOptions {
        src_zone_tol_3d: face_zone_tol_3d,
        do_boundary_intersections: false,
        use_uv_classification: true,
        ..PointClassifyOptions::default()
    };
    let classified = ignored(match lb {
        LazyBrep::Prepared(b) => point_classify_prepared(k, b, f, uv, &mut pt_class, options)
            .map_err(|e| match e {
                SolidError::Unported { .. } => SolidError::PreparationRequired {
                    operation: OP_TIGHT,
                },
                e => e,
            }),
        _ => point_classify(k, lb.get_mut()?, f, uv, &mut pt_class, options),
    })?
    .is_some();
    Ok(classified.then(|| pt_class.point_class()))
}

/// A side of a cell [`face_directed_max_with`] set aside as monotone that no other cell holds
/// (#16356, [`hold_set_aside_sides`]): the line `u = at` (`u_fixed`) or `v = at` from `lo` to
/// `hi` along it, the greater side of the set-aside cell, which spans `strip` across it.
#[derive(Debug, Clone, Copy)]
struct OpenSide {
    u_fixed: bool,
    at: f64,
    lo: f64,
    hi: f64,
    strip: (f64, f64),
}

/// The cells [`face_directed_max_with`] set aside as monotone (4.), each with the ways it rises
/// ([`patch_rises`]), and what [`hold_set_aside_sides`] needs of the search to hold their
/// sides: the boxes of the face's trims where it is searched within them, the surface's knots
/// along u and v, and the ends of the start cell along u and along
/// v where the surface closes over them (a side at one end is then the side at the other).
struct SetAside<'a> {
    cells: Vec<(Extent2d, Vec<Rise>)>,
    trims: Option<&'a [[f64; 4]]>,
    knots_u: &'a [f64],
    knots_v: &'a [f64],
    wrap_u: Option<(f64, f64)>,
    wrap_v: Option<(f64, f64)>,
}

/// The set-aside cells by one of their sides, as [`hold_set_aside_sides`] matches them:
/// keyed by whether the side is `u = at` and the bits of `at`, each the cell's span along the
/// side and its index in [`SetAside::cells`].
type Spans = BTreeMap<(bool, u64), Vec<(f64, f64, usize)>>;

/// How many times [`side_directed_max`] divides a piece of a side at most. A piece stops
/// before, once its control values are level to [`EFF_ZERO_SQRT`] or its middle is one of its
/// ends (a side from 0 would take about 1074 halvings to that), and this bounds the explicit
/// stack's depth.
const SIDE_MAX_DEPTH: u32 = 64;

/// `best` raised to the greatest `S . dir` at a point inside the face on the sides of the
/// cells [`face_directed_max_with`] set aside as monotone (`set_aside`) that no other cell
/// holds (#16356).
///
/// A cell is set aside (4.) because the face's highest point in it lies on the face's
/// boundary, which `best` holds, or on a side it rises toward, which is the neighbouring
/// cell's too. A neighbour decided by any other rule holds the shared side: its bound, its
/// solve, its least value and the limits each take the whole cell, sides included. A
/// neighbour set aside rising away from the side passes it on to its own rising side. Such a
/// chain ends at a cell decided otherwise or at a side of the start cell: the box of the
/// face's trims, or the face's domain, whose points in the face are on its boundary, save
/// where the surface closes over the domain, whose two ends are then one side, matched as
/// any other. That leaves two cases, searched here after the cells, so that `best` is as high
/// as they make it:
/// - Head on: the neighbour rises toward the side as well. The side is a ridge, the surface's
///   partial across it changing sign (a C0 knot: a rising patch has a partial of that sign at
///   its end), and nothing holds it. Its part shared with the neighbour is
///   searched ([`side_directed_max`]).
/// - Across: the neighbour rises only along the side, so it passes the side on to its own
///   rising side across the first one. Passes that come back round to the first cell close
///   at a corner, the one point their sides share, and nothing else holds it: each such
///   corner, where the neighbour's rising side meets the side, is evaluated, and counts when
///   it is higher than `best` and inside the face.
///
/// Sides are matched by their exact parameters: cells are divided at values every cell on
/// either side of a cut takes from the same expression.
#[allow(clippy::too_many_arguments)]
fn hold_set_aside_sides(
    k: &Kernel,
    lb: &mut LazyBrep<'_>,
    f: FaceId,
    surface: &Surface,
    zone_tol: f64,
    dir: Vec3,
    mut best: f64,
    limits: SearchLimits,
    set_aside: &SetAside<'_>,
) -> Result<f64> {
    // (`0.0 +` makes -0 and 0 one key)
    let key = |at: f64| (0.0 + at).to_bits();
    // A cell's ends along the way it rises, then across it.
    let ends = |cell: &Extent2d, along_v: bool| {
        if along_v {
            (cell.min().y, cell.max().y, cell.min().x, cell.max().x)
        } else {
            (cell.min().x, cell.max().x, cell.min().y, cell.max().y)
        }
    };
    // The side a cell rising `up` along a way toward `at` shares with the cells across it:
    // across a seam, the other end of the start cell.
    let across_seam = |along_v: bool, up: bool, at: f64| {
        let wrap = if along_v {
            set_aside.wrap_v
        } else {
            set_aside.wrap_u
        };
        match wrap {
            Some((lo, hi)) if up && at == hi => lo,
            Some((lo, hi)) if !up && at == lo => hi,
            _ => at,
        }
    };
    // The set-aside cells by their lesser and by their greater sides: (whether the side is
    // `u = at`, `at`).
    // (the cells on one side of a line do not overlap, so their spans along it are disjoint:
    // sorted by where they start, they are sorted by where they end too, and the spans
    // meeting one are a run of them)
    let mut by_lesser_side: Spans = BTreeMap::new();
    let mut by_greater_side: Spans = BTreeMap::new();
    for (i, (cell, _)) in set_aside.cells.iter().enumerate() {
        k.check_cancelled(OP_TIGHT)?;
        for along_v in [false, true] {
            let (lesser, greater, from, to) = ends(cell, along_v);
            by_lesser_side
                .entry((!along_v, key(lesser)))
                .or_default()
                .push((from, to, i));
            by_greater_side
                .entry((!along_v, key(greater)))
                .or_default()
                .push((from, to, i));
        }
    }
    for spans in by_lesser_side
        .values_mut()
        .chain(by_greater_side.values_mut())
    {
        spans.sort_by(|a, b| a.0.total_cmp(&b.0));
    }
    let mut sides: Vec<OpenSide> = Vec::new();
    let mut corners: BTreeSet<(u64, u64)> = BTreeSet::new();
    let mut corner_points: Vec<Point2> = Vec::new();
    for (cell, rises) in &set_aside.cells {
        k.check_cancelled(OP_TIGHT)?;
        for rise in rises {
            let (lesser, greater, from, to) = ends(cell, rise.along_v);
            let at = if rise.up { greater } else { lesser };
            let shared = key(across_seam(rise.along_v, rise.up, at));
            let across = if rise.up {
                by_lesser_side.get(&(!rise.along_v, shared))
            } else {
                by_greater_side.get(&(!rise.along_v, shared))
            };
            let spans = across.map_or(&[][..], Vec::as_slice);
            // (the first span ending past this one's start, then on while they start before
            // its end)
            let first = spans.partition_point(|&(_, other_to, _)| other_to <= from);
            let meeting = spans
                .get(first..)
                .unwrap_or(&[])
                .iter()
                .take_while(|&&(other_from, _, _)| other_from < to);
            for &(other_from, other_to, j) in meeting {
                let Some((_, other_rises)) = set_aside.cells.get(j) else {
                    continue;
                };
                let (lo, hi) = (from.max(other_from), to.min(other_to));
                if lo >= hi {
                    continue;
                }
                // away: the neighbour's own rising side holds it
                if other_rises.contains(rise) {
                    continue;
                }
                let head_on = Rise {
                    along_v: rise.along_v,
                    up: !rise.up,
                };
                if other_rises.contains(&head_on) {
                    // (once, from the cell below the side)
                    if rise.up {
                        sides.push(OpenSide {
                            u_fixed: !rise.along_v,
                            at,
                            lo,
                            hi,
                            strip: (lesser, greater),
                        });
                    }
                    continue;
                }
                for other_rise in other_rises {
                    let w = if other_rise.up { other_to } else { other_from };
                    let uv = if rise.along_v {
                        Point2::new(w, at)
                    } else {
                        Point2::new(at, w)
                    };
                    if corners.insert((key(uv.x), key(uv.y))) {
                        corner_points.push(uv);
                    }
                }
            }
        }
    }
    for uv in corner_points {
        k.check_cancelled(OP_TIGHT)?;
        let value = directed_value(k, surface, uv, dir)?;
        if value > best + EFF_ZERO_SQRT
            && classify_uv(k, lb, f, uv, zone_tol)? == Some(PointClassType::Face)
        {
            best = value;
        }
    }
    // The sides' pieces at their limits count apart from `best`, which the pieces' rules
    // compare with, so that only values the face takes decide them.
    let mut held = best;
    let mut searched = 0usize;
    for side in &sides {
        let knots = if side.u_fixed {
            set_aside.knots_v
        } else {
            set_aside.knots_u
        };
        let (found, bound) = side_directed_max(
            k,
            lb,
            f,
            surface,
            zone_tol,
            dir,
            best,
            knots,
            set_aside.trims,
            side,
            limits,
            &mut searched,
        )?;
        best = found;
        held = held.max(bound);
    }
    Ok(best.max(held))
}

/// `S . dir` at `uv` of `surface`.
fn directed_value(k: &Kernel, surface: &Surface, uv: Point2, dir: Vec3) -> Result<f64> {
    let mut eval = SurfaceEval::with_uv(k, Some(surface), uv.x, uv.y);
    let pos = eval_pos(&mut eval)?;
    Ok(pos.x * dir.x + pos.y * dir.y + pos.z * dir.z)
}

/// The greatest `S . dir` at a point inside the face on `side` ([`hold_set_aside_sides`]),
/// found as [`face_directed_max_with`] finds a cell's, in one parameter: `best` raised by
/// values the face takes there, and a bound on the pieces left undecided (`-inf` without
/// one). The side is divided into pieces, at a knot inside a piece ([`cell_division_knot`])
/// else at its middle, each bounded by the control values of the row of the cell's subpatch
/// at the side ([`cell_patch`], [`side_row_range`]), which are the isocurve's there. A piece
/// is decided by:
/// 1. its greatest control value is no more than `best`;
/// 2. its middle is inside the face: its value raises `best`, and 1. is asked again;
/// 3. its least control value, less the subpatch's rounding, is above `best` and the zone
///    tolerance, or no trim's box meets it ([`clear_of_trims`]), so no trim crosses it, and
///    its middle is outside the face: all of it is;
///
/// otherwise it is divided. A piece stops, and counts with its own bound
/// ([`unsolved_cell_top`]), when:
/// - its control values are level to [`EFF_ZERO_SQRT`] (its values are within that of its
///   middle's). Its middle is then not inside the face (2. would have taken it). Outside, the
///   piece meets the face only across a trim, whose edges the face's box holds, within the
///   piece's level of its values there: it adds nothing (beside a trim, where 3. can't decide
///   it, that bound would be the zone tolerance above `best`, a box looser than the face).
///   Only a piece whose middle's classification failed is no more than the zone tolerance
///   above `best` (else 3. would have taken it): its bound exceeds `best` by at most the zone
///   tolerance, [`EFF_ZERO_SQRT`] and twice the subpatch's rounding, the margin 3. keeps for
///   a trim, as a cell beside a trim does. A procedural blend's piece adds its net's
///   certified distance from the definition, twice, as its bounds do;
/// - it no longer divides, or is past [`SIDE_MAX_DEPTH`] or the cell limit (the pieces of
///   every side `searched` count against `limits.max_cells` among themselves): it counts as
///   a cell at the search's limits does, with its row's bound.
#[allow(clippy::too_many_arguments)]
fn side_directed_max(
    k: &Kernel,
    lb: &mut LazyBrep<'_>,
    f: FaceId,
    surface: &Surface,
    zone_tol: f64,
    dir: Vec3,
    mut best: f64,
    knots: &[f64],
    trims: Option<&[[f64; 4]]>,
    side: &OpenSide,
    limits: SearchLimits,
    searched: &mut usize,
) -> Result<(f64, f64)> {
    let rounding = patch_base(k, surface)?.and_then(sub_patch_rounding);
    // (a procedural blend's net lies within its definition's certified bound of it)
    let net_gap = match surface.kind() {
        SurfaceKind::ProceduralBlend(pb) => pb.def.bound,
        _ => 0.0,
    };
    let mut held = f64::NEG_INFINITY;
    let mut pieces: Vec<(f64, f64, u32)> = vec![(side.lo, side.hi, 0)];
    while let Some((lo, hi, depth)) = pieces.pop() {
        k.check_cancelled(OP_TIGHT)?;
        let (s0, s1) = side.strip;
        let cell = if side.u_fixed {
            Extent2d::from_bounds(s0, lo, s1, hi)
        } else {
            Extent2d::from_bounds(lo, s0, hi, s1)
        };
        let row =
            cell_patch(k, surface, &cell)?.and_then(|patch| side_row_range(&patch, side, dir));
        let top = row.map(|(_, most)| most + net_gap);
        // 1.
        if top.is_some_and(|top| top <= best + EFF_ZERO_SQRT) {
            continue;
        }
        let middle = 0.5 * (lo + hi);
        let (uv, piece) = if side.u_fixed {
            (
                Point2::new(side.at, middle),
                Extent2d::from_bounds(side.at, lo, side.at, hi),
            )
        } else {
            (
                Point2::new(middle, side.at),
                Extent2d::from_bounds(lo, side.at, hi, side.at),
            )
        };
        let value = directed_value(k, surface, uv, dir)?;
        let above = row
            .zip(rounding)
            .is_some_and(|((least, _), rounding)| least - net_gap - rounding > best + zone_tol);
        let clear = trims.is_some_and(|trims| clear_of_trims(trims, &piece));
        // (classified only where 2. or 3. can use it)
        let class = if value > best + EFF_ZERO_SQRT || above || clear {
            classify_uv(k, lb, f, uv, zone_tol)?
        } else {
            None
        };
        // 2.
        if class == Some(PointClassType::Face) {
            best = best.max(value);
            if top.is_some_and(|top| top <= best + EFF_ZERO_SQRT) {
                continue;
            }
        }
        // 3. (`above` was asked of `best` before 2., which a middle outside leaves as it was)
        if (above || clear) && class == Some(PointClassType::Unknown) {
            continue;
        }
        let at = cell_division_knot(knots, lo, hi).unwrap_or(middle);
        let level = row.is_some_and(|(least, most)| most - least <= EFF_ZERO_SQRT);
        // (a piece without a subpatch divides on, as a cell does, to one that has one)
        let exhausted = level || !(lo < at && at < hi) || depth >= SIDE_MAX_DEPTH || {
            *searched += 1;
            *searched > limits.max_cells
        };
        // A level piece whose middle is outside the face meets the face only across a trim,
        // where the face's edges are held: its values there are within its level of theirs.
        if level && class == Some(PointClassType::Unknown) {
            continue;
        }
        if exhausted {
            let hull = row.map(|(_, most)| most);
            held = held.max(unsolved_cell_top(k, lb, f, surface, &cell, hull, dir)?);
            continue;
        }
        pieces.push((lo, at, depth + 1));
        pieces.push((at, hi, depth + 1));
    }
    Ok((best, held))
}

/// The least and greatest control value `P . dir` of the row of `patch` (a subpatch over a
/// piece of `side`'s cell) at the side: the control points of the isocurve there, which
/// bound it. The whole net's when the patch ends past the side (a subpatch snapped out to
/// knots), which bounds it as well; `None` without a net, or with a weight not positive or a
/// NaN.
fn side_row_range(patch: &BSplineSurface, side: &OpenSide, dir: Vec3) -> Option<(f64, f64)> {
    let control = patch.control_point_net().ok()?;
    let (nu, nv) = (control.u_count, control.v_count);
    if nu == 0 || nv == 0 || control.points.len() != nu * nv {
        return None;
    }
    if !control.weights.is_empty()
        && (control.weights.len() != control.points.len()
            || control.weights.iter().any(|w| !is_positive(*w)))
    {
        return None;
    }
    // (`copy_sub_patch` ends a subpatch at the cell's own bound where it does not snap to a
    // knot past it; a patch past the side is bounded by its whole net)
    let domain = patch.natural_uv_domain();
    let end = if side.u_fixed {
        domain.max().x
    } else {
        domain.max().y
    };
    // (the row at the side: `i = nu - 1` along u, or `j = nv - 1` along v. A patch past the
    // side, a face's domain overhanging its surface's or a knot snapped to, is bounded by
    // its whole net: its greatest is the side's, the strip rising toward the side, and its
    // least only weaker, so 3. and the level test decide less there.)
    let whole = end != side.at;
    let (is, js) = match (whole, side.u_fixed) {
        (true, _) => (0..nu, 0..nv),
        (false, true) => (nu - 1..nu, 0..nv),
        (false, false) => (0..nu, nv - 1..nv),
    };
    let mut range: Option<(f64, f64)> = None;
    for i in is {
        for j in js.clone() {
            let p = control.points.get(i * nv + j)?;
            let value = p.x * dir.x + p.y * dir.y + p.z * dir.z;
            if value.is_nan() {
                return None;
            }
            range = Some(range.map_or((value, value), |(lo, hi)| (lo.min(value), hi.max(value))));
        }
    }
    range
}

/// What the enclosure of a surface's definition ([`NetSurface::partials`]) proves of
/// `S . dir` over a cell.
#[derive(Debug, Clone, Copy)]
struct NetCell {
    /// No point of the cell exceeds it.
    top: f64,
    /// `S . dir` is monotone over the cell along u or along v: its partial that way keeps
    /// one sign.
    monotone: bool,
}

/// [`NetCell`] of `cell` from `net`, the enclosure of a surface without a subpatch (an
/// offset's: its base's net, its point and first partials enclosed over the cell); `None`
/// where the enclosure refuses the cell (a pole of the base, a box past its net) or its bound
/// is not finite.
fn net_cell(net: &NetSurface, cell: &Extent2d, dir: Vec3) -> Result<Option<NetCell>> {
    let w = V3 {
        x: Ivl::new(cell.min().x, cell.max().x),
        y: Ivl::new(cell.min().y, cell.max().y),
        z: Ivl::from(0.0),
    };
    let (partials, slack) = match net.partials(&[w], 1, 0) {
        Ok(p) => p,
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Err(_) => return Ok(None),
    };
    let along =
        |q: V3<Ivl>| Ivl::from(dir.x) * q.x + Ivl::from(dir.y) * q.y + Ivl::from(dir.z) * q.z;
    // (the slack bounds how far the continued net, past its end by rounding, is from the
    // surface: a bound on the point, none on the partials)
    let top = round_up(along(partials.at(0, 0)).hi + slack);
    let one_sign = |i: Ivl| i.lo > 0.0 || i.hi < 0.0;
    let monotone =
        slack == 0.0 && (one_sign(along(partials.at(1, 0))) || one_sign(along(partials.at(0, 1))));
    Ok(top.is_finite().then_some(NetCell { top, monotone }))
}

/// The greatest `S . dir` over the trimmed region of the face's surface, raised to `best`,
/// which comes in as the greatest over the face's vertices and edges (`sm_FaceDirectedMax`,
/// WR-588). One solve over the whole domain gives the surface's greatest point there, which
/// may lie outside the trim while the face's own greatest lies inside it, so the domain is
/// divided into cells, each decided by:
/// 1. its greatest value is no more than `best`: nothing in it is higher;
/// 2. a point taking its greatest value lies in the face: that value is the face's there;
/// 3. its least value exceeds `best`: the cell lies in one region above `best`, which no
///    point of the face's boundary reaches, so the region is wholly outside the face (the
///    point of 2 says outside);
/// 4. `S . dir` is monotone over it ([`cell_rises`]): the face's highest point in it is
///    on the face's boundary or on a side it rises toward, which `best` and the
///    neighbouring cells hold, save where the neighbour rises toward it too or passes it
///    round a corner: those sides and corners are searched after the cells
///    ([`hold_set_aside_sides`], #16356);
///
/// otherwise the cell is divided ([`cell_division`]: at the knots inside it, a way within
/// one span left whole while the other has a knot inside, else at its middles; WR-651).
/// A B-spline face's cells left at [`FACE_EXTREME_MAX_CELLS`] go to [`greatest_first::settle`]
/// (#37200). Any other cell left at [`FACE_EXTREME_MAX_DEPTH`] or past that limit counts
/// with its own bound (its enclosure's, else [`unsolved_cell_top`]). The cells are an explicit stack (no recursion), taken last
/// first, as the fork's.
///
/// Not the fork's (#13753): a solve's greatest is a value the surface takes, a lower
/// bound on the cell's greatest, so the fork's 1.–3. on it can set aside a cell with a
/// higher point the solve missed. A cell of a B-spline face, open both ways or closed in one
/// (#23004), (its subpatch, [`cell_patch`]) is decided on its control points instead: 1. on their greatest; 2. a
/// solve's value at a point in the face only raises `best`; 3. on their least, less the
/// subpatch's rounding, above `best` and the zone tolerance, with every solution
/// classified outside; at the limits it counts with its own bound; and a way along which
/// its control values are level is not halved. A procedural blend's cell is also skipped
/// before solving when its net hull, extraction rounding and certificate bound it below
/// `best` (#18809). Retained blend cells and other faces keep the fork's rules.
///
/// Not the fork's (#21660): on a surface open both ways the cells start from the box of
/// the face's trims ([`trims_domain`]), and a cell those trims do not meet whose middle is
/// outside the face is set aside ([`cell_outside_face`]). A surface without a subpatch (an
/// offset) is bounded over a cell by the enclosure of its definition ([`net_cell`]): 1. on
/// that bound before solving, 4. on its first partials, a cell without a solution divided
/// as a subpatch's, and the bound counted at the limits. Its solved cells keep the fork's
/// rules: the enclosure is first order in the cell's size (over the whole trim box of a
/// quarter cylinder of radius 1.5 it allows x up to 2.84), so cells decided on it alone
/// would be divided to the limits around every greatest value inside the face.
fn face_directed_max(
    k: &Kernel,
    lb: &mut LazyBrep<'_>,
    f: FaceId,
    surface: &Surface,
    uv_domain: &Extent2d,
    face_zone_tol_3d: f64,
    dir: Vec3,
    best: f64,
) -> Result<f64> {
    face_directed_max_with(
        k,
        lb,
        f,
        surface,
        uv_domain,
        face_zone_tol_3d,
        dir,
        best,
        SearchLimits {
            max_depth: FACE_EXTREME_MAX_DEPTH,
            max_cells: FACE_EXTREME_MAX_CELLS,
        },
        &mut |lb, solve_on, cell, dir| {
            cell_directed_max(
                k,
                lb,
                f,
                surface,
                solve_on,
                face_zone_tol_3d,
                cell,
                dir,
                |_| {},
            )
        },
    )
}

/// Radius at an interior contact with an axial support plane. Use the same
/// directed extrema as the face box, but count only evaluated points that
/// classify inside the trims and reach the plane. An enclosure alone cannot
/// provide a contact radius.
pub(crate) fn axial_support_radius(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    z: f64,
    dir: Vec3,
    tolerance: f64,
) -> Result<Option<f64>> {
    let surface = face_surface(b, f, OP_TIGHT)?.clone_for_evaluation()?;
    if matches!(surface.kind(), SurfaceKind::Plane(_)) {
        return Ok(None);
    }
    let domain = b.face(f)?.uv_domain;
    let zone = zone_tol3d(k, b.face(f)?.tolerance);
    let mut radius: Option<f64> = None;
    face_directed_max_with(
        k,
        &mut LazyBrep::from(b),
        f,
        &surface,
        &domain,
        zone,
        dir,
        dir.z * z - tolerance - EFF_ZERO_SQRT,
        SearchLimits {
            max_depth: FACE_EXTREME_MAX_DEPTH,
            max_cells: FACE_EXTREME_MAX_CELLS,
        },
        &mut |lb, solve_on, cell, search_dir| {
            cell_directed_max(k, lb, f, &surface, solve_on, zone, cell, search_dir, |p| {
                if search_dir == dir && (p.z - z).abs() <= tolerance {
                    let r = det::hypot(p.x, p.y);
                    radius = Some(radius.map_or(r, |previous| previous.max(r)));
                }
            })
        },
    )?;
    Ok(radius)
}

/// How far [`face_directed_max_with`] divides: [`FACE_EXTREME_MAX_DEPTH`] and
/// [`FACE_EXTREME_MAX_CELLS`] in [`face_directed_max`].
#[derive(Debug, Clone, Copy)]
struct SearchLimits {
    max_depth: u32,
    max_cells: usize,
}

/// Solves a cell for [`face_directed_max_with`]: the surface to solve on (the cell's
/// subpatch, or the face's surface), the cell and the direction; [`cell_directed_max`] in
/// [`face_directed_max`].
type CellSolve<'a, 'b> =
    dyn FnMut(&mut LazyBrep<'b>, &Surface, &Extent2d, Vec3) -> Result<CellDirectedMax> + 'a;

/// [`face_directed_max`] within `limits`, each cell solved by `solve`; `zone_tol` is the
/// face's zone tolerance, how far its trim may lie from its edges.
#[allow(clippy::too_many_arguments)]
fn face_directed_max_with<'b>(
    k: &Kernel,
    lb: &mut LazyBrep<'b>,
    f: FaceId,
    surface: &Surface,
    uv_domain: &Extent2d,
    zone_tol: f64,
    dir: Vec3,
    mut best: f64,
    limits: SearchLimits,
    solve: &mut CellSolve<'_, 'b>,
) -> Result<f64> {
    // (`IsKindOf(SmBSplineSurface_TYPE)`: `GetKnots` through `GetOrCreateGwNurbPointer`.)
    // The knots of the base whose subpatches decide the cells ([`patch_base`]: a
    // procedural blend's or a ball patch's net too, as the fork's are kinds of
    // SmBSplineSurface), not only of the surfaces with a B-spline box
    // ([`has_b_spline_box`]): a rational subpatch is read monotone only within one span
    // ([`patch_rises`]), and a cell over a knot of the net halved at its middles alone
    // never comes to lie within one span (WR-651). Along a trim the surface runs past,
    // a blend's cells on its net's knot lines then stayed undecided to the depth and cell
    // limits, an exact solve each, and counted with the solver's greatest outside the
    // face (`a_round_trimmed_by_a_plane_it_runs_past_is_boxed_to_the_plane`).
    let (knots_u, knots_v) = if patch_base(k, surface)?.is_some() {
        (
            surface.knots_with_nurb(k, SurfParamType::U, None)?.0,
            surface.knots_with_nurb(k, SurfParamType::V, None)?.0,
        )
    } else {
        (Vec::new(), Vec::new())
    };
    // A B-spline face is decided cell by cell on its exact subpatch over the cell
    // ([`cell_patch`]); any other face on its own surface. A face closed in a way has
    // subpatches over its cells as well: a closed loop's net is one over its period, and a
    // cell within it is one patch. Decided on a solve instead, such a cell had only the
    // solve's value to bound it, and a ridge inside the face took no value of the solve's:
    // the loft's side face bulges to 40.1244 at the end of its sections' major axis, 2.1 mm
    // past its greatest edge, and the whole-domain solve found 38 there (#23004).
    let by_patch = matches!(surface.kind(), SurfaceKind::BSpline(_));
    // #21660: on a surface open both ways over its natural domain (no loop of it can be
    // stored a period away, [`holds_point_beside_hole`]), the face lies within its trims'
    // boxes. The search starts from their box ([`trims_domain`]), not from the surface's
    // whole domain, whose points past the trim are not the face's, and a cell they do not
    // meet whose middle is outside is set aside ([`cell_outside_face`]). A face with a trim
    // curve or a box missing, or a box not finite, keeps the whole domain.
    let natural = surface.natural_uv_domain_with_nurb(k)?;
    let open = !surface
        .is_closed(k, &natural, SurfParamType::U, None, false)?
        .0
        && !surface
            .is_closed(k, &natural, SurfParamType::V, None, false)?
            .0;
    let trims = if open {
        ignored(crate::query::contact::trim_boxes(k, lb.get(), f))?
            .flatten()
            .filter(|t| !t.is_empty() && t.iter().flatten().all(|x| x.is_finite()))
    } else {
        None
    };
    // A surface without a subpatch (an offset) is bounded over a cell by the enclosure of its
    // definition ([`net_cell`]), as a B-spline's subpatch bounds it by its control points.
    let net = if patch_base(k, surface)?.is_none() {
        let probe = Point2::new(
            0.5 * (uv_domain.min().x + uv_domain.max().x),
            0.5 * (uv_domain.min().y + uv_domain.max().y),
        );
        ignored(NetSurface::of_exact(k, surface, &[probe]))?.flatten()
    } else {
        None
    };
    // How far a subpatch's control points may lie from their exact values (3. and 4. below).
    let rounding = patch_base(k, surface)?.and_then(sub_patch_rounding);
    let blend_margin = match surface.kind() {
        SurfaceKind::ProceduralBlend(pb) if pb.bound().is_finite() && pb.bound() >= 0.0 => {
            sub_patch_rounding(pb.net())
                .map(|rounding| round_up(rounding + pb.bound()))
                .filter(|margin| margin.is_finite())
        }
        _ => None,
    };
    let start = trims
        .as_deref()
        .map_or(*uv_domain, |t| trims_domain(t, uv_domain));
    let mut cells: Vec<(Extent2d, u32)> = vec![(start, 0)];
    let mut divided = 0usize;
    // The cells set aside as monotone (4.), with the ways each rises. Without the trims' box,
    // the start cell is the face's domain, whose ends along a way the surface closes over
    // them are one side (#16356).
    let wrap = |param: SurfParamType, lo: f64, hi: f64| -> Result<Option<(f64, f64)>> {
        if trims.is_some() {
            return Ok(None);
        }
        Ok(surface
            .is_closed(k, &start, param, None, false)?
            .0
            .then_some((lo, hi)))
    };
    let mut set_aside = SetAside {
        cells: Vec::new(),
        trims: trims.as_deref(),
        knots_u: &knots_u,
        knots_v: &knots_v,
        wrap_u: wrap(SurfParamType::U, start.min().x, start.max().x)?,
        wrap_v: wrap(SurfParamType::V, start.min().y, start.max().y)?,
    };
    while let Some((cell, depth)) = cells.pop() {
        k.check_cancelled(OP_TIGHT)?;
        // For a unit-axis direction, S . dir <= hull(B) + extraction rounding +
        // |S - B|. Both sums are rounded upward. The certificate and the covering
        // subpatch prove this even for a closed blend; no solve or classification
        // is needed when the entire cell cannot enlarge the box (#18809).
        if let Some(margin) = blend_margin {
            let hull = cell_patch(k, surface, &cell)?.and_then(|patch| patch_hull_max(&patch, dir));
            if hull.is_some_and(|hull| round_up(hull + margin) <= best) {
                continue;
            }
        }
        // The cell's subpatch and the greatest `P . dir` of its control points, which no
        // point of the cell exceeds (each is a convex combination of them).
        let patch = if by_patch {
            cell_patch(k, surface, &cell)?
                .and_then(|patch| patch_hull_max(&patch, dir).map(|hull| (patch, hull)))
        } else {
            None
        };
        // 1., from the control points: nothing in the cell is higher than `best`.
        if patch
            .as_ref()
            .is_some_and(|(_, hull)| *hull <= best + EFF_ZERO_SQRT)
        {
            continue;
        }
        // ... and from the definition's enclosure, for a surface without a subpatch.
        let enclosed = match &net {
            Some(net) => net_cell(net, &cell, dir)?,
            None => None,
        };
        if enclosed.is_some_and(|c| c.top <= best + EFF_ZERO_SQRT) {
            continue;
        }
        // (after the bounds, which need no classification)
        if let Some(trims) = trims.as_deref() {
            if cell_outside_face(k, lb, f, trims, &cell, zone_tol)? {
                continue;
            }
        }
        let sub = patch
            .as_ref()
            .map(|(patch, _)| cell_sub_surface(surface, patch.clone()));
        let solve_on = sub.as_ref().unwrap_or(surface);
        let top = solve(lb, solve_on, &cell, dir)?;
        if let Some((patch, hull)) = &patch {
            // (#13753) A solved value is one the surface takes, no bound on the cell's
            // greatest: the solve over a whole Mixed chamfer face found its edges' value
            // and missed a dip of 7.2e-4 inside it. With the control points to bound the
            // cell, a value at a point in the face only raises `best` (2.), and 1. is asked
            // again of the hull. 3. takes the least control point, less the subpatch's
            // rounding, above `best` and the zone tolerance (the trim lies within it of the
            // edges `best` holds), so no trim curve crosses the cell, and every solution
            // classified outside: the whole cell is.
            best = best.max(top.face_top);
            if *hull <= best + EFF_ZERO_SQRT {
                continue;
            }
            if top.outside
                && patch_hull_max(patch, -dir)
                    .zip(rounding)
                    .is_some_and(|(least, rounding)| -least - rounding > best + zone_tol)
            {
                continue;
            }
        } else if top.found {
            if top.top <= best + EFF_ZERO_SQRT {
                continue;
            }
            if top.in_face {
                best = top.top;
                continue;
            }
            let least = solve(lb, solve_on, &cell, -dir)?;
            if least.found && -least.top > best {
                continue;
            }
        } else if patch.is_none() && enclosed.is_none() {
            // No solution to decide by: the surface's loose box over the cell holds it.
            best = best.max(loose_top(k, lb, f, surface, &cell, dir)?);
            continue;
        }
        // (a cell whose subpatch or enclosure gives no solution, its greatest value on its
        // sides, is left to the tests below and its parts, as one whose greatest is outside
        // the face)
        // 4. The ways the cell rises are kept: its rising sides are held after the search
        // ([`hold_set_aside_sides`], #16356). An offset's enclosure tells only that it is
        // monotone, not which way, and its sides are left to its neighbours.
        let rises = match &patch {
            Some((patch, _)) => patch_rises(patch, dir, rounding),
            None if enclosed.is_some_and(|c| c.monotone) => continue,
            None => cell_rises(k, surface, &cell, dir, rounding)?,
        };
        if !rises.is_empty() {
            set_aside.cells.push((cell, rises));
            continue;
        }
        let exhausted = depth >= limits.max_depth || {
            divided += 1;
            divided > limits.max_cells
        };
        // Not the fork's (#37200): at the cell limit the cells left, this one among them, are
        // still to be cut finer where it matters most.
        if let (true, Some(rounding), true) =
            (divided > limits.max_cells, rounding, patch.is_some())
        {
            cells.push((cell, depth));
            let search = greatest_first::Search {
                face: f,
                surface,
                dir,
                zone_tol,
                rounding,
                limits,
            };
            let left = std::mem::take(&mut cells);
            best = greatest_first::settle(k, lb, &search, left, best, &mut set_aside, solve)?;
            break;
        }
        if exhausted {
            // The cell's own bound, never below `best`: no point of the cell lies above it
            // (#16249: its `-BIG_DOUBLE` threw away the box so far). Not the solver's
            // greatest (#21660): its point is outside the face here (one inside decided the
            // cell above), and a solve's value bounds nothing (#13753). The bound is the
            // definition's enclosure where there is one, else the control points of the
            // cell's subpatch (the face's own, or its base's) with their rounding, else the
            // surface's loose box over the cell ([`unsolved_cell_top`]).
            let bound = match (enclosed, &patch) {
                (Some(c), _) => c.top,
                (None, Some((_, hull))) => {
                    unsolved_cell_top(k, lb, f, surface, &cell, Some(*hull), dir)?
                }
                (None, None) => {
                    let hull = cell_patch(k, surface, &cell)?.and_then(|p| patch_hull_max(&p, dir));
                    unsolved_cell_top(k, lb, f, surface, &cell, hull, dir)?
                }
            };
            best = best.max(bound);
            continue;
        }
        let (u0, v0, u1, v1) = (cell.min().x, cell.min().y, cell.max().x, cell.max().y);
        // WR-651 (tangency-labs/smlib@326de73): divided at a knot inside the cell, a way
        // within one span left whole while the other has one, else at the middles.
        let (at_u, at_v) = match (cell_division(&knots_u, &knots_v, &cell), &patch) {
            // (#13753) a way along which the control values are level is not halved: its
            // halves have the same hull, so a greatest value along a line inside the face
            // (a cylinder's) would double its cells at every depth to the cell limit
            ((Some(u), Some(v)), Some((patch, _))) => {
                if patch_level_along(patch, dir, true) {
                    (Some(u), None)
                } else if patch_level_along(patch, dir, false) {
                    (None, Some(v))
                } else {
                    (Some(u), Some(v))
                }
            }
            (at, _) => at,
        };
        let us = match at_u {
            Some(u) => [(u0, u), (u, u1)].to_vec(),
            None => [(u0, u1)].to_vec(),
        };
        let vs = match at_v {
            Some(v) => [(v0, v), (v, v1)].to_vec(),
            None => [(v0, v1)].to_vec(),
        };
        let child_depth = depth + 1;
        for &(lo_v, hi_v) in &vs {
            for &(lo_u, hi_u) in &us {
                cells.push((Extent2d::from_bounds(lo_u, lo_v, hi_u, hi_v), child_depth));
            }
        }
    }
    hold_set_aside_sides(k, lb, f, surface, zone_tol, dir, best, limits, &set_aside)
}

// ---- classification curves ----------------------------------------------------------------

/// What the classifications of this module need of the caller's classification
/// handles: besides naming and resolving them ([`CurveOnClassifyObjects`]), taking the
/// curves a classification makes.
pub trait ClassifyCurveObjects<O: ClassObject>: CurveOnClassifyObjects<O> {
    /// Takes `curve` (the classification curve, `m_cpCurve`) and `uv_curve` (its UV
    /// curve, `m_cpUVCurve1`, when it is a different curve), replacing curves stored by
    /// an earlier call, and returns their handles.
    ///
    /// # Errors
    ///
    /// When the handle type cannot name them.
    fn set_classify_curves(
        &mut self,
        curve: Curve,
        uv_curve: Option<Curve>,
    ) -> Result<(O, Option<O>)>;
}

/// [`ClassifyCurveObjects`] over [`LoopObject`] handles of the B-rep `b`: the face, its
/// surface, the B-rep topology, edge curves and UV trim curves are the handles
/// [`LoopObject::from_face`], [`LoopObject::from_face_surface`],
/// [`LoopObject::from_topology`], [`LoopObject::from_edge_curve`] and
/// [`LoopObject::from_trim_curve`] name, the two classification curves those of
/// [`LoopObject::from_classify_curve`], the target loops [`LoopObject::as_loop`].
/// Handles resolve to the geometry and stored tolerances of `b`, as the B-rep objects
/// upstream's pointers name.
#[derive(Debug)]
pub struct LoopObjectCurves<'b, O> {
    b: &'b Brep,
    f: FaceId,
    face: O,
    surface: Option<O>,
    curve_handles: (O, O),
    curve: Option<(O, Curve)>,
    uv_curve: Option<(O, Curve)>,
}

impl<'b, O: LoopObject> LoopObjectCurves<'b, O> {
    /// The handles of face `f` of `b`.
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] ([`NO_CURVE_HANDLES`]) when `O` cannot name the face,
    /// the two classification curves, the B-rep topology, edge curves or trim curves (a
    /// limitation of the handle type, which callers must not mistake for an upstream
    /// status).
    pub fn new(b: &'b Brep, f: FaceId) -> Result<Self> {
        let no = || null(OP_OBJECTS, NO_CURVE_HANDLES);
        // a handle type names every entity of a kind or none (LoopObject), so the
        // first ids answer for all
        let v0 = crate::topology::VertexId::from_index(0);
        let e0 = EdgeId::from_index(0);
        let eu0 = EdgeuseId::from_index(0);
        let vu0 = crate::topology::VertexuseId::from_index(0);
        let names_topology = O::from_topology(EntityRef::Vertex(v0)).is_some()
            && O::from_topology(EntityRef::Edge(e0)).is_some()
            && O::from_topology(EntityRef::Vertexuse(vu0)).is_some()
            && O::from_topology(EntityRef::Edgeuse(eu0)).is_some()
            && O::from_edge_curve(e0).is_some()
            && O::from_trim_curve(eu0).is_some();
        if !names_topology {
            return Err(no());
        }
        let surface = if b.face(f)?.surface.is_some() {
            O::from_face_surface(f)
        } else {
            None
        };
        Ok(Self {
            b,
            f,
            face: O::from_face(f).ok_or_else(no)?,
            surface,
            curve_handles: (
                O::from_classify_curve(false).ok_or_else(no)?,
                O::from_classify_curve(true).ok_or_else(no)?,
            ),
            curve: None,
            uv_curve: None,
        })
    }

    /// The stored classification curve.
    #[must_use]
    pub fn classify_curve(&self) -> Option<&Curve> {
        self.curve.as_ref().map(|(_, c)| c)
    }

    /// The stored UV curve of the classification curve.
    #[must_use]
    pub fn classify_uv_curve(&self) -> Option<&Curve> {
        self.uv_curve.as_ref().map(|(_, c)| c)
    }

    /// The same handles and classification curves resolved against `b`, a copy of the
    /// B-rep these were made for (same ids) that holds what the classification's lazy
    /// queries left on it: the UV trim curves and tolerances upstream's later queries
    /// read from the one B-rep.
    #[must_use]
    pub(crate) fn rebind(self, b: &Brep) -> LoopObjectCurves<'_, O> {
        LoopObjectCurves {
            b,
            f: self.f,
            face: self.face,
            surface: self.surface,
            curve_handles: self.curve_handles,
            curve: self.curve,
            uv_curve: self.uv_curve,
        }
    }

    /// The handle of `t`; [`Self::new`] checked that `O` names topology, so the face
    /// handle fallback is never taken.
    fn topology(&self, t: EntityRef) -> O {
        O::from_topology(t).unwrap_or(self.face)
    }
}

impl<O: LoopObject + PartialEq> ClassGeometry<O> for LoopObjectCurves<'_, O> {
    fn curve(&self, o: O) -> Option<&Curve> {
        if let Some((_, c)) = [&self.curve, &self.uv_curve]
            .into_iter()
            .flatten()
            .find(|(h, _)| *h == o)
        {
            return Some(c);
        }
        if let Some(e) = o.as_edge_curve() {
            return self.b.edge(e).ok()?.curve.as_ref();
        }
        if let Some(eu) = o.as_trim_curve() {
            return eu1::uv_trim_curve(self.b, eu).ok()?.0;
        }
        None
    }

    fn surface(&self, o: O) -> Option<&Surface> {
        if self.surface == Some(o) {
            return self.b.face(self.f).ok()?.surface.as_ref();
        }
        None
    }

    fn volume(&self, _o: O) -> Option<&Volume> {
        None
    }

    fn point(&self, _o: O) -> Option<Point3> {
        None
    }

    fn classification_vertex_point(&self, vertex: O) -> Option<Point3> {
        match vertex.as_topology()? {
            EntityRef::Vertex(v) => self.b.vertex(v).ok().map(|v| v.point),
            _ => None,
        }
    }

    fn topology_zone_tol_3d(&self, object: O) -> Option<f64> {
        if object == self.face {
            return self.b.face(self.f).ok().map(|f| f.tolerance);
        }
        match object.as_topology()? {
            EntityRef::Vertex(v) => self.b.vertex(v).ok().map(|v| v.tolerance),
            EntityRef::Edge(e) => self.b.edge(e).ok().map(|e| e.tolerance),
            EntityRef::Face(f) => self.b.face(f).ok().map(|f| f.tolerance),
            _ => None,
        }
    }

    /// The face handle and the topology handles ([`LoopObject::as_topology`]) name
    /// entities of `b`, so the classification reaches their members (`SmEdge::GetCurve`,
    /// `SmEdge::GetVertex`, ...) as upstream's pointers do.
    fn topology_entity(&self, object: O) -> Option<(&Brep, EntityRef)> {
        if object == self.face {
            return Some((self.b, EntityRef::Face(self.f)));
        }
        object.as_topology().map(|t| (self.b, t))
    }

    fn topology_handle(&self, entity: EntityRef) -> Option<O> {
        match entity {
            EntityRef::Face(f) if f == self.f => Some(self.face),
            _ => O::from_topology(entity),
        }
    }
}

impl<O: LoopObject + PartialEq> CurveOnClassifyObjects<O> for LoopObjectCurves<'_, O> {
    fn face(&self, _f: FaceId) -> O {
        self.face
    }

    fn vertex(&self, v: crate::topology::VertexId) -> O {
        self.topology(EntityRef::Vertex(v))
    }

    fn edge(&self, e: EdgeId) -> O {
        self.topology(EntityRef::Edge(e))
    }

    fn vertexuse(&self, vu: crate::topology::VertexuseId) -> O {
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

    fn face_surface(&self, _f: FaceId) -> Option<O> {
        self.surface
    }

    fn loop_id(&self, tgt_loop: O) -> Option<LoopId> {
        tgt_loop.as_loop()
    }

    fn direct_brep_boundary(&self) -> bool {
        let v0 = EntityRef::Vertex(crate::topology::VertexId::from_index(0));
        let e0 = EdgeId::from_index(0);
        let v_ok =
            O::from_topology(v0).is_some_and(|h| h != self.face && h.as_topology() == Some(v0));
        let e_ok =
            O::from_edge_curve(e0).is_some_and(|h| h != self.face && h.as_edge_curve() == Some(e0));
        v_ok && e_ok
    }
}

impl<O: LoopObject + PartialEq> ClassifyCurveObjects<O> for LoopObjectCurves<'_, O> {
    fn set_classify_curves(
        &mut self,
        curve: Curve,
        uv_curve: Option<Curve>,
    ) -> Result<(O, Option<O>)> {
        let (h, hu) = self.curve_handles;
        self.curve = Some((h, curve));
        self.uv_curve = None;
        let Some(uv) = uv_curve else {
            return Ok((h, None));
        };
        self.uv_curve = Some((hu, uv));
        Ok((h, Some(hu)))
    }
}

// ---- sm_FaceClassifyUVLine --------------------------------------------------------------------

/// `sm_FaceClassifyUVLine`: classifies the UV line from `uv_start` to `uv_end` (a new
/// 2D line, handed to `objects`) against face `f` into `cc` (reset, then the line with
/// its natural interval, zone tolerance `src_zone_tol_3d` and the face's surface as
/// surface 1, then [`curve_on_classify`] with point classification).
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for coinciding end points (upstream's `NER` of the
/// missing line) and a face without surface; those of the classification reset,
/// `objects` and [`curve_on_classify`] (whose status is returned, `SER`).
pub fn face_classify_uv_line<O: ClassObject>(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    objects: &mut impl ClassifyCurveObjects<O>,
    uv_start: Point2,
    uv_end: Point2,
    src_zone_tol_3d: f64,
    cc: &mut CurveClassification<O>,
) -> Result<()> {
    let line = uv_line(k, uv_start, uv_end, cc)?;

    // Figure a tolerance for the CurveClassification (never read upstream)
    let surface = face_surface(b, f, OP_UV_LINE)?;
    approx_derivative_lengths(k, surface, &b.face(f)?.uv_domain)?;

    load_uv_line(k, f, objects, line, src_zone_tol_3d, cc)?;

    // ask the face to classify the curve
    curve_on_classify(k, b, f, objects, true, cc, false, false, true)?;
    Ok(())
}

/// [`face_classify_uv_line`] on the face's own B-rep in place (`objects`'
/// [`crate::query::face::p2::FaceBrep::brep`], [`curve_on_classify_mut`]): what the classification makes on the
/// B-rep stays there, as upstream's `const` `CurveOnClassify` leaves it.
///
/// # Errors
///
/// As [`face_classify_uv_line`].
pub fn face_classify_uv_line_mut<O: ClassObject>(
    k: &Kernel,
    f: FaceId,
    objects: &mut (impl ClassifyCurveObjects<O> + CurveOnClassifyBrep<O>),
    uv_start: Point2,
    uv_end: Point2,
    src_zone_tol_3d: f64,
    cc: &mut CurveClassification<O>,
) -> Result<()> {
    let line = uv_line(k, uv_start, uv_end, cc)?;

    // Figure a tolerance for the CurveClassification (never read upstream)
    let b = objects.brep();
    let surface = face_surface(b, f, OP_UV_LINE)?;
    approx_derivative_lengths(k, surface, &b.face(f)?.uv_domain)?;

    load_uv_line(k, f, objects, line, src_zone_tol_3d, cc)?;

    // ask the face to classify the curve
    curve_on_classify_mut(k, f, objects, true, cc, false, false, true)?;
    Ok(())
}

/// `sm_FaceClassifyUVLine` up to the tolerance: resets `cc` and builds the UV line.
fn uv_line<O: ClassObject>(
    k: &Kernel,
    uv_start: Point2,
    uv_end: Point2,
    cc: &mut CurveClassification<O>,
) -> Result<Line> {
    // init output
    cc.reset(k, &ResetOptions::default())?;

    // build UVLine
    let start = Point3::new(uv_start.x, uv_start.y, 0.0);
    let end = Point3::new(uv_end.x, uv_end.y, 0.0);
    Line::create_line_segment(2, start, end, None).map_err(|e| {
        crate::error::Failure::new(OP_UV_LINE, QueryFailure::UvLineNotMade)
            .caused_by(e)
            .into_error()
    })
}

/// `sm_FaceClassifyUVLine` after the tolerance: loads `line` into `cc`.
fn load_uv_line<O: ClassObject>(
    k: &Kernel,
    f: FaceId,
    objects: &mut impl ClassifyCurveObjects<O>,
    line: Line,
    src_zone_tol_3d: f64,
    cc: &mut CurveClassification<O>,
) -> Result<()> {
    // Load the new curve into the CurveClassification so that curve gets deleted by
    // rCurveClassification. Also need to pass Domain and Tolerance. [B327]
    let domain = line.natural_interval();

    // Note: ReSet() tells the CC that pNewUVLine is owned, so it will be deleted.
    let (h, _) = objects.set_classify_curves(Curve::from(line), None)?;
    cc.reset(
        k,
        &ResetOptions {
            curve: Some(h),
            interval: Some(domain),
            uv_curve: Some(h),
            zone_tol_3d: src_zone_tol_3d,
            is_curve_owned: true,
            is_curve_current: true,
            surface1: objects.face_surface(f),
            ..ResetOptions::default()
        },
    )
}

// ---- sms_FindAndClassifyLoopBisector -------------------------------------------------------

/// The outputs of [`find_and_classify_loop_bisector`] besides the classification and
/// the curves left in the caller's [`ClassifyCurveObjects`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LoopBisector {
    /// `rbClassifyCrv_StartOnSeam`.
    pub start_on_seam: bool,
    /// `rbClassifyCrv_StopOnSeam`.
    pub stop_on_seam: bool,
    /// `rebCLassifyCrv_Closed3d`: `None` (`SM_TS_UNINIT`) when no classification curve
    /// was built, else whether its end points coincide (`SmTol::IsDegenerate`).
    pub closed_3d: Option<bool>,
    /// Whether a classification curve was built (`rpCrvOnSurf != NULL`).
    pub has_curve: bool,
}

/// Searches points whose corresponding mask bit is set; indices >= 64 have no bit.
fn find_element_in_masked_array(arr: &[Point3], p: Point3, mask: u64) -> bool {
    arr.iter().enumerate().any(|(ii, &e)| {
        let bit = u32::try_from(ii)
            .ok()
            .and_then(|s| 1u64.checked_shl(s))
            .unwrap_or(0);
        (mask & bit) != 0 && p.approx_eq(e)
    })
}

/// `sms_FindAndClassifyLoopBisector`: for `SmFace::ClassifyLoops`, classifies a UV
/// line through the boundary of target loop `loops[target]` of face `f` into `cc`
/// against the loops not yet classified (not in `marked`) and the outer, top and bottom
/// loops. Edge uses of the loop are tried in CCW order (skipping struts, cracks, seams,
/// edges on a pole and short edges unless none is left: then the longest one); each
/// mid point drops to the surface, and lines through it at up to 6 angles (2 iso lines
/// on a doubly periodic surface, angles spanning the domain for a missing seam) are
/// classified until one meets no edge coincidentally and no vertex (or one vertex on a
/// pole). The last line tried stays in `cc` and `objects`.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a face domain not inside the surface's natural
/// domain, an edge use without edge or an edge without curve (upstream's
/// `AERN_MSG(.., SM_ERR_INVALID_INPUT, ..)`), an edge interval not inside its curve's
/// interval (`SM_EFF_ZERO * 1000`), a target index out of range, a missing loop use and
/// a face without surface; those of the surface drop,
/// the classification reset and `objects`; [`SolidError::Unported`] from the callees.
#[allow(clippy::too_many_arguments)]
pub fn find_and_classify_loop_bisector<O: LoopObject + PartialEq>(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    target: usize,
    loops: &[LoopId],
    ios: &[ClassifyLoopIo],
    marked: &BTreeSet<LoopId>,
    props: &FaceProps<O>,
    objects: &mut impl ClassifyCurveObjects<O>,
    cc: &mut CurveClassification<O>,
) -> Result<LoopBisector> {
    let mut out = LoopBisector {
        start_on_seam: false,
        stop_on_seam: false,
        closed_3d: None,
        has_curve: false,
    };
    find_and_classify_loop_bisector_into(
        k, b, f, target, loops, ios, marked, props, objects, cc, &mut out,
    )?;
    Ok(out)
}

/// [`find_and_classify_loop_bisector`] with upstream's out-parameters: `out` is
/// initialised (no seam, `closed_3d` `None`, no curve) after the face domain check and
/// keeps what the bisector set when it fails later (`SmFace::ClassifyLoops` ignores the
/// status and reads the seam flags), as upstream's references do; `has_curve` is set
/// only on success (`rpCrvOnSurf` is assigned at the end).
///
/// # Errors
///
/// As [`find_and_classify_loop_bisector`].
#[allow(clippy::too_many_arguments)]
pub fn find_and_classify_loop_bisector_into<O: LoopObject + PartialEq>(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    target: usize,
    loops: &[LoopId],
    ios: &[ClassifyLoopIo],
    marked: &BTreeSet<LoopId>,
    props: &FaceProps<O>,
    objects: &mut impl ClassifyCurveObjects<O>,
    cc: &mut CurveClassification<O>,
    out: &mut LoopBisector,
) -> Result<()> {
    find_and_classify_loop_bisector_cached(
        k,
        b,
        f,
        target,
        loops,
        ios,
        marked,
        props,
        objects,
        cc,
        out,
        &mut CurveOnClassifyCache::default(),
    )
}

/// [`find_and_classify_loop_bisector_into`] on the query state `cache`: `IsSeam` and the
/// classifications run on its snapshot of `b`, where the UV trim curves, tolerance growth
/// and gap caches they make stay for the caller to keep
/// ([`CurveOnClassifyCache::apply_uv_trim_updates`]), as upstream's on the face's own
/// B-rep.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
pub(crate) fn find_and_classify_loop_bisector_cached<O: LoopObject + PartialEq>(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    target: usize,
    loops: &[LoopId],
    ios: &[ClassifyLoopIo],
    marked: &BTreeSet<LoopId>,
    props: &FaceProps<O>,
    objects: &mut impl ClassifyCurveObjects<O>,
    cc: &mut CurveClassification<O>,
    out: &mut LoopBisector,
    cache: &mut CurveOnClassifyCache,
) -> Result<()> {
    let surface = face_surface(b, f, OP_BISECTOR)?;

    // check state - FaceDomain within SurfaceDomain
    let face_uv_domain = b.face(f)?.uv_domain;
    let surf_uv_domain = surface.natural_uv_domain_with_nurb(k)?;
    if !face_uv_domain.is_contained_by(&surf_uv_domain, 0.0) {
        return Err(null(
            OP_BISECTOR,
            "FaceUVDomain Not contained by SurfaceUVDomain",
        ));
    }

    // init output
    *out = LoopBisector {
        start_on_seam: false,
        stop_on_seam: false,
        closed_3d: None,
        has_curve: false,
    };
    cc.reset(k, &ResetOptions::default())?;
    let mut has_curve = false;

    // locals
    let tgt_loop = *loops
        .get(target)
        .ok_or_else(|| null(OP_BISECTOR, "target loop index out of range"))?;
    let mut sample_cnt: usize = 6; // number of angles checked for UVCurve (even SampleCounts work best)
    let mut found = false;
    let mut trim_interval = Extent1d::new();
    let mut longest_eu: Option<EdgeuseId> = None;
    let mut longest_is_seam = false;
    let mut max_edge_length = 0.0;
    let doubly_periodic = !props.closed_u.is_false() && !props.closed_v.is_false();
    let zone_tol_3d_face = zone_tol3d(k, b.face(f)?.tolerance);
    // (sPN, sEdgeEnds and sUV keep their values when an ignored evaluation fails)
    let mut sp = [Vec3::UNDEF; 2];
    let mut ends = [Vec3::UNDEF; 2];
    let mut uv1 = Vec2::UNDEF;
    let mut start_uv = Vec2::UNDEF;
    let mut end_uv = Vec2::UNDEF;

    // get pLoop->Edgeuses for the Target Loop (guarantees UVTrimLine XSects the TgtLoop)
    let tgt_lu = b
        .loop_(tgt_loop)?
        .loopuse
        .ok_or_else(|| null(OP_BISECTOR, "loop without loop use"))?;
    let edgeuses = loopuse::edgeuses(b, tgt_lu, None, None)?;
    let n_eu = edgeuses.len();

    // For pLoop EveryEdgeuse - evaluate a MidPoint and Try and find A UVTrimCurve
    // orientation that satisfies the above constraints
    for (ii, &eu_ii) in edgeuses.iter().enumerate() {
        let mut eu = eu_ii;
        let is_last = ii + 1 >= n_eu;
        let e = eu1::edge(b, eu)?
            .ok_or_else(|| null(OP_BISECTOR, "Given Loop->Edgeuse is not attached to Edge"))?;
        let curve = b
            .edge(e)?
            .curve
            .as_ref()
            .ok_or_else(|| null(OP_BISECTOR, "Given Loop->Edge is not attached to Curve"))?;
        let edge_ivl = b.edge(e)?.interval;
        let curve_ivl = curve.natural_interval();
        if !edge_ivl.is_contained_by(&curve_ivl, EFF_ZERO * 1000.0) {
            return Err(null(
                OP_BISECTOR,
                "TargetEdgeuse->Edge->Ivl is not contained in TargetEdgeuse->Edge->Curve->Ivl",
            ));
        }

        // Edge midpoint (status ignored)
        if let Some(v) = ignored(curve.evaluate(k, edge_ivl.mid(), 1, true, true))? {
            sp = pv(&v, OP_BISECTOR)?;
        }

        // Get Edge length - save longest edge in case we have to use it later
        if let Some(p) = ignored(curve.evaluate_point(k, edge_ivl.min()))? {
            ends[0] = p;
        }
        if let Some(p) = ignored(curve.evaluate_point(k, edge_ivl.max()))? {
            ends[1] = p;
        }
        let half0 = ends[0].distance(sp[0]);
        let half1 = ends[1].distance(sp[0]);
        let this_length = max2(half0, half1);
        // (IsSeam may attach missing UV trim curves: on the classifications' snapshot)
        let edge_is_seam = topo_edge::is_seam(k, cache.snapshot(k, b), e)?;
        if longest_eu.is_none()
            || (this_length > max_edge_length && (!longest_is_seam || edge_is_seam))
        {
            max_edge_length = this_length;
            longest_eu = Some(eu);
            longest_is_seam = edge_is_seam;
        }

        // skip strut, crack, and seam edges - count the edgeuses on this Edge in this
        // loop, if even - its a crack, strut, or seam edge
        let in_loop = topo_edge::edgeuses(b, e, None, Some(EntityRef::Loopuse(tgt_lu)))?;
        if in_loop.len() % 2 == 0 {
            // when more edges remain to be tested - skip this strut, crack, or seam edge
            if !is_last {
                continue;
            } else if let Some(l) = longest_eu {
                // all edges fail culling tests - use the longest one seen
                eu = l;
            } else {
                continue;
            }
        } // end pEdge is a Struct, Crack or Seam check

        // skip edge evaluations on singularities
        if props.poles != SS_NONE
            && find_element_in_masked_array(&props.pole_points, sp[0], props.poles)
        {
            // when more edges remain to be tested - skip this edge on Singularity
            if !is_last {
                continue;
            } else if let Some(l) = longest_eu {
                eu = l;
            } else {
                continue;
            }
        } // end EdgeSmpPt is on the SurfSingularity check

        // skip short edges - if all edges are short use the longest edge
        let edge_zone_tol = zone_tol3d(k, b.edge(e)?.tolerance);
        if half0 < edge_zone_tol * 10.0 || half1 < edge_zone_tol * 10.0 {
            // when more edges remain to be tested - skip this short edge
            if !is_last {
                continue;
            } else if let Some(l) = longest_eu {
                eu = l;
            } else {
                continue;
            }
        } // end skip small edge check

        // arrive here when we have a likely Edgeuse and EdgeuseSmpPt from which to run
        // the classification

        // when UVTrimCurve is available - use UVTrimCurve to get pUVGuess
        // (note: the edge interval and sample point stay those of edge use ii)
        let uv_guess = match eu1::uv_trim_curve(b, eu)?.0 {
            Some(uv_trim) => {
                let g = ignored(uv_trim.evaluate_point(k, edge_ivl.mid()))?.unwrap_or(Vec3::UNDEF);
                Some(Point2::new(g.x, g.y))
            }
            None => None,
        };

        // Drop Edge->MidPoint to Surface to UVPoint ThroughPoint for upcoming UVTrimCurve.
        let drop = surface.drop_point::<crate::surface::surface::p4::NoObject>(
            k,
            sp[0],
            &surf_uv_domain,
            &DropPointOptions {
                guess_uv: uv_guess,
                ..DropPointOptions::default()
            },
        )?;
        // skip this edgeuse if something goes wrong
        if !drop.success {
            continue;
        }
        let uv0 = drop.result_uv;

        // Drop EdgeTan to Surface (status ignored)
        if let Some(v) = ignored(drop_vectors_at(
            k,
            surface,
            uv0,
            Side::Left,
            Side::Left,
            &[sp[1]],
        ))?
        .and_then(|v| v.first().copied())
        {
            uv1 = v;
        }

        // Surface normal at Drop Point (status ignored; only drawn upstream)
        ignored(surface.evaluate_normal(k, uv0, Side::Left, Side::Left))?;

        // Rotation Range to search for 'good' classify curve
        let drop_tan_deg = rad2deg(det::atan2(uv1.y, uv1.x)); // Rtn: [-Pi to Pi] => [-180 to 180]
        let mut ang_range_deg = Extent1d::from_raw(drop_tan_deg - 90.0, drop_tan_deg + 90.0);
        let mut missing_seam_sampling = false;

        // Adjust sAngRangeDeg as needed
        if doubly_periodic {
            // doubly periodic surface -> ClassifyCrv must run SeamToSeam and be Closed3d
            let _ = ang_range_deg.set_min_max(0.0, 90.0);
            sample_cnt = 2;
            out.start_on_seam = true;
            out.stop_on_seam = true;
        } else if matches!(
            props.bad_missing_seam_dir,
            SurfParamType::U | SurfParamType::V | SurfParamType::Both
        ) {
            // remember we went through this branch - later we pick the sampling order
            // based on this value
            missing_seam_sampling = true;

            // get the angle to every corner from the DropPoint
            let mut corner_ang_deg = [0.0_f64; 4];
            for (jj, ang) in corner_ang_deg.iter_mut().enumerate() {
                let corner = match jj {
                    0 => Point2::new(face_uv_domain.u_min(), face_uv_domain.v_min()),
                    1 => Point2::new(face_uv_domain.u_max(), face_uv_domain.v_min()),
                    2 => Point2::new(face_uv_domain.u_max(), face_uv_domain.v_max()),
                    _ => Point2::new(face_uv_domain.u_min(), face_uv_domain.v_max()),
                };
                let dir = corner - uv0;
                *ang = rad2deg(det::atan2(dir.y, dir.x)); // Rtn: -Pi to Pi => -180, 180

                // place all angles in range 0 to 360 picking 0.0 for case 2 and 360.0
                // for case 1 when angle is 0.0
                // (case 0: range 180 to 270; case 1: range 270 to 360)
                if (jj == 0 && *ang < (180.0 - EFF_ZERO)) || (jj == 1 && *ang < (270.0 - EFF_ZERO))
                {
                    *ang += 360.0;
                }

                if *ang < 0.0 {
                    *ang += 360.0;
                }
            }

            // adjust the UVCurve angle range so only UVCurves that span the UVDomain in
            // the proper direction are considered
            let [mut c0, c1, mut c2, mut c3] = corner_ang_deg;
            let (d_min, d_max) = if props.bad_missing_seam_dir == SurfParamType::U {
                c0 -= 180.0;
                let c1 = c1 - 180.0;
                (max2(c0, c2), crate::math::min2(c1, c3))
            } else {
                c0 += 180.0;
                c2 += 360.0;
                c3 += 180.0;
                (max2(c1, c3), crate::math::min2(c0, c2))
            };
            // (status ignored upstream: an empty range leaves the interval unchanged)
            let _ = ang_range_deg.set_min_max(d_min, d_max);

            // shorten the rotation angle to back off the corners (avoids vertex
            // intersections
            ang_range_deg.expand_relative(-0.05);
        } // end MissingSeam need to adjust the rotation angle range check

        // for every trial angle
        for jj in 0..sample_cnt {
            // Make next CrvOnSurf to classify from DropPoint:[UVPoint, UVVec]
            let smp_inc = if missing_seam_sampling {
                sample_cnt / 2
            } else {
                0
            };
            let tgt_indx = (jj + smp_inc) % sample_cnt;
            #[allow(clippy::cast_precision_loss)] // small sample indices
            let t = if tgt_indx == 0 {
                0.0
            } else if tgt_indx == sample_cnt - 1 {
                1.0
            } else {
                tgt_indx as f64 / (sample_cnt - 1) as f64
            };
            let mut angle_deg = ang_range_deg.evaluate(t);

            // avoid ClassifyCurves nearly tangent to EdgeCurve at DropPoint
            if (angle_deg - drop_tan_deg).abs() < 5.0 {
                angle_deg += 5.0;
            }

            // for doubly periodic surfaces - only build isolines
            if doubly_periodic {
                angle_deg = if jj == 0 { 0.0 } else { 90.0 };
            }

            // Map dAngleDeg to a dir vector
            let uv_dir = Vec2::new(det::cos(deg2rad(angle_deg)), det::sin(deg2rad(angle_deg)));

            // build UVLine to use as the UVClassificationCurve
            if let Some(ivl) = surf_uv_domain.intersect_with_infinite_line(uv0, uv_dir, None, None)
            {
                trim_interval = ivl;
            }
            start_uv = surf_uv_domain.clamp_point(uv0 + uv_dir * trim_interval.min());
            end_uv = surf_uv_domain.clamp_point(uv0 + uv_dir * trim_interval.max());

            let uv_trim_line = Line::from_points(
                Point3::new(start_uv.x, start_uv.y, 0.0),
                Point3::new(end_uv.x, end_uv.y, 0.0),
                2,
            );

            // Map UVClassificationCurve to 3d through the Face->Surface
            let uv_curve = Curve::from(uv_trim_line);
            let crv_on_surf = CrvOnSurf::new(
                k,
                uv_curve.clone_for_evaluation()?,
                surface.clone_for_evaluation()?,
                Some(surf_uv_domain),
                0,
            )?;
            let crv_ivl = crv_on_surf.natural_interval();
            let (start_pt, end_pt) = (
                crv_on_surf.evaluate_point(k, crv_ivl.min()),
                crv_on_surf.evaluate_point(k, crv_ivl.max()),
            );
            let (h_curve, h_uv) =
                objects.set_classify_curves(Curve::from(crv_on_surf), Some(uv_curve))?;
            has_curve = true;

            // set CrvClassification object with current ClassifyCrv
            cc.reset(
                k,
                &ResetOptions {
                    curve: Some(h_curve),
                    interval: Some(crv_ivl),
                    uv_curve: h_uv,
                    zone_tol_3d: props.zone_tol_3d,
                    ..ResetOptions::default()
                },
            )?;

            // set Classify to Target TgtLoops only
            cc.set_tgt_loops_only(true);

            // build the TgtLoop list (all unmarked loops and the outer loop if it exists
            // and is known)
            for (kk, &l) in loops.iter().enumerate() {
                // skip marked loops (except an identified outer loop or potential outer
                // loop)
                if marked.contains(&l) {
                    let containment = ios
                        .get(kk)
                        .ok_or_else(|| {
                            null(OP_BISECTOR, "classify loop record index out of range")
                        })?
                        .containment;
                    if !matches!(
                        containment,
                        ContainmentType::OuterLoop
                            | ContainmentType::TopLoop
                            | ContainmentType::BotLoop
                    ) {
                        continue;
                    }
                }

                // add Unmarked or Outer Loop to CrvClassification Tgt list
                cc.add_tgt_loop(O::from_loop(l));
            } // end iter kk every Loop building current TgtLoop list

            // Classify the sCrvOnSurf against this Loop and all unmarked loops only
            // (status ignored)
            ignored(curve_on_classify_cached(
                k, b, f, objects, true, cc, true, true, false, cache,
            ))?;

            // get the classification curve vertex intersections
            let vertices = cc.find_vertex_objects(&*objects, None)?;
            let coin_edges = cc.find_edge_objects(&*objects, None, 1)?; // 1 = get CoincidentEdges only

            let zone_tol_3d_sq = zone_tol_3d_face * zone_tol_3d_face;

            // When the pCrvClassification is far from any tolerance problems - use it to
            // classify the loop
            if coin_edges.is_empty() {
                let verts = &vertices.vertices;
                let clean = if verts.is_empty() {
                    true
                } else if props.poles != SS_NONE && verts.len() == 1 {
                    let v0 = verts
                        .first()
                        .and_then(LoopObject::as_vertex)
                        .ok_or_else(|| null(OP_BISECTOR, "vertex classification without vertex"))?;
                    let vp = b.vertex(v0)?.point;
                    let pole = |i: usize| -> Result<Point3> {
                        props
                            .pole_points
                            .get(i)
                            .copied()
                            .ok_or_else(|| null(OP_BISECTOR, "pole point index out of range"))
                    };
                    ((props.poles & SS_UMIN) != 0
                        && zone_tol_3d_sq > (pole(0)? - vp).length_squared())
                        || ((props.poles & SS_VMIN) != 0
                            && zone_tol_3d_sq > (pole(1)? - vp).length_squared())
                        || ((props.poles & SS_UMAX) != 0
                            && zone_tol_3d_sq > (pole(2)? - vp).length_squared())
                        || ((props.poles & SS_VMAX) != 0
                            && zone_tol_3d_sq > (pole(3)? - vp).length_squared())
                } else {
                    false
                };
                if clean {
                    found = true;
                }
            }

            // other output - rebCLassifyCrv_Closed3d (computed after the loop upstream,
            // on the last curve built)
            // (statuses ignored upstream)
            let start_pt = ignored(start_pt)?.unwrap_or(Vec3::UNDEF);
            let end_pt = ignored(end_pt)?.unwrap_or(Vec3::UNDEF);
            out.closed_3d = Some(is_degenerate_vec3(k, end_pt - start_pt, None));

            if found {
                break;
            }
        } // end iter jj, trial ClassifyCurves

        // arrive here when bFound == FALSE - did not find a good ClassifyCurve (need to
        // use an okay one); bFound == TRUE - found a tolerance free clean classification
        if found {
            // use this classification in the next section
            break;
        }
    } // end iter ii, every Loop->edge looking for a good UVTrimCurve Loop bisector

    // Classify the actual endpoints, including circumferential samples on a singly
    // periodic surface. Surface periodicity alone does not identify them.
    out.start_on_seam = surface.is_on_seam(k, start_uv, None)?.on_seam;
    out.stop_on_seam = surface.is_on_seam(k, end_uv, None)?.on_seam;

    // set remaining output
    out.has_curve = has_curve;

    // all done
    Ok(())
}

// ---- SmFace::SectorClassifyCurveOn ----------------------------------------------------------

pub use crate::query::face::p1::ClassifyProblem;

/// One edge use bounding the sector of [`sector_classify_curve_on`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SectorEdgeuse {
    /// `cpEU1` / `cpEU2`: the face edge use crossed by the curve.
    pub edgeuse: EdgeuseId,
    /// `dEU1Param`: the edge parameter of the curve/edge intersection.
    pub param: f64,
    /// `sEdge1ZoneTol3d`: the zone tolerance of the edge.
    pub zone_tol_3d: f64,
    /// `eEU1Orientation`: [`OrientType::Same`] for a sector bounded by the edge moving
    /// forward, [`OrientType::Opposite`] backward.
    pub orientation: OrientType,
}

/// The arguments of [`sector_classify_curve_on`].
#[derive(Debug, Clone, Copy)]
pub struct SectorClassifyInput<'c> {
    /// The first edge use (`cpEU1`, `dEU1Param`, `sEdge1ZoneTol3d`, `eEU1Orientation`).
    pub eu1: SectorEdgeuse,
    /// The second edge use (the same as the first, with the opposite orientation, for
    /// a crossing in an edge's interior).
    pub eu2: SectorEdgeuse,
    /// `crCurve`: a 2D or 3D curve on the face.
    pub curve: &'c Curve,
    /// `crCurveInterval`: the interval with an end at the crossing.
    pub curve_interval: Extent1d,
    /// `eCurveOrientation`: [`OrientType::Same`] classifies the curve at the interval's
    /// minimum moving forward, [`OrientType::Opposite`] at its maximum moving backward.
    pub curve_orientation: OrientType,
    /// `sCurveZoneTol3d`: the zone tolerance of the curve's source.
    pub curve_zone_tol_3d: f64,
    /// `bIsOnSingularityPoint`: the crossing is a surface singularity.
    pub on_singularity: bool,
    /// `sUVofSingularity`.
    pub singularity_uv: Point2,
    /// `bUVSpaceOkay` (upstream default `TRUE`): the UV loop containment may resolve a
    /// doubtful classification.
    pub uv_space_okay: bool,
}

/// The result of [`sector_classify_curve_on`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct SectorClass {
    /// `rbIsInsideThisFaceSector`.
    pub inside: bool,
    /// `rbPossibleProblem`.
    pub possible_problem: bool,
    /// `reClassifyProblem`.
    pub problem: ClassifyProblem,
}

/// `SmEdgeuse::EvaluateBinormal(t, bUse3DOnly, rPnt, rBin, &rTan)`: no parameter
/// direction asked (`pOptUVVector` defaults to null).
fn evaluate_binormal(
    k: &Kernel,
    b: &mut Brep,
    eu: EdgeuseId,
    parameter: f64,
    use_3d_only: bool,
) -> Result<BinormalEval> {
    crate::topology::edgeuse::p3::evaluate_binormal(
        k,
        b,
        eu,
        parameter,
        use_3d_only,
        &crate::topology::edgeuse::p3::BinormalOptions::default(),
    )
}

/// `(p * v) * p`: `v` projected onto the plane with normal `p` (and rotated a quarter
/// turn), the upstream cross products.
fn project(p: Vec3, v: Vec3) -> Vec3 {
    p.cross(v).cross(p)
}

/// Not upstream (tangency-labs/solidcraft#22578): the UV points of the face use's other
/// sectors at the vertex of vertex use `vu`, one per other vertex use of the vertex in that
/// face use ([`sector_classify_curve_on`]'s retry, whose loop tells no two apart); `None`
/// when one has no UV point.
///
/// # Errors
///
/// Those of the vertex use's links and of [`vertexuse::compute_uv_point`].
fn other_sector_uvs(
    k: &Kernel,
    b: &mut Brep,
    vu: crate::topology::VertexuseId,
) -> Result<Option<Vec<Point2>>> {
    let vertex =
        vertexuse::vertex(b, vu)?.ok_or_else(|| null(OP_SECTOR, "vertex use without vertex"))?;
    let faceuse = vertexuse::faceuse(b, vu)?;
    let mut uvs = Vec::new();
    for other in crate::topology::vertex::vertexuses(b, vertex)? {
        if other != vu && vertexuse::faceuse(b, other)? == faceuse {
            match vertexuse::compute_uv_point(k, b, other, true) {
                Ok(uv) => uvs.push(uv),
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Err(_) => return Ok(None),
            }
        }
    }
    Ok(Some(uvs))
}

/// Not upstream (#15247): whether face `f` holds `uv`, a point that its inner loop `hole`,
/// measured clockwise, does not wind around ([`sector_classify_curve_on`]'s retry). The
/// face holds it when its outer loop winds it counter-clockwise and none of its inner
/// loops, `hole` included, winds it. Each loop reads `uv` moved by whole periods of a
/// closed surface towards the middle of that loop's UV box
/// ([`into_loop_period`]), so a hole whose trims run past the seam is read in its own
/// period. Any other reading (a boundary point, an unknown winding, an outer loop that
/// winds nothing) is not held.
///
/// # Errors
///
/// Those of the loop list, the surface's closure test, the trim boxes and
/// [`contains_uv_point`].
fn holds_point_beside_hole(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    hole: LoopId,
    uv: Point2,
    tol: f64,
) -> Result<bool> {
    let surface = face_surface(b, f, OP_SECTOR)?.clone_for_evaluation()?;
    let domain = surface.natural_uv_domain_with_nurb(k)?;
    let closed_u = surface
        .is_closed(k, &domain, SurfParamType::U, None, false)?
        .0;
    let closed_v = surface
        .is_closed(k, &domain, SurfParamType::V, None, false)?
        .0;
    let periods = (
        closed_u.then(|| domain.x_length()),
        closed_v.then(|| domain.y_length()),
    );
    let loops = crate::topology::face::p2::loops(b, f, false, None)?;
    if !loops.contains(&hole) {
        return Ok(false);
    }
    for l in loops {
        let at = into_loop_period(k, b, l, uv, periods)?;
        let c = contains_uv_point(k, b, l, None, at, tol)?;
        let held = if loopuse::is_outer_loop(b, l)? {
            c.containment == PointContainment::Inside && c.orientation == OrientType::Same
        } else {
            c.containment == PointContainment::Outside
        };
        if !held {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Not upstream (#15247): `uv` moved by the whole `periods` (`(u, v)`, `None` where the
/// surface is open) that bring it nearest the middle of loop `l`'s UV box (the union of
/// its UV trim curves' boxes); `uv` itself on an open surface or for a loop without trim
/// curves.
///
/// # Errors
///
/// Those of the loop's edge uses and the trim boxes.
fn into_loop_period(
    k: &Kernel,
    b: &Brep,
    l: LoopId,
    uv: Point2,
    periods: (Option<f64>, Option<f64>),
) -> Result<Point2> {
    if periods.0.is_none() && periods.1.is_none() {
        return Ok(uv);
    }
    let mut lo = Point2::new(f64::INFINITY, f64::INFINITY);
    let mut hi = Point2::new(f64::NEG_INFINITY, f64::NEG_INFINITY);
    for eu in loopuse::loop_edgeuses(b, l)? {
        let Some(trim) = eu1::uv_trim_curve(b, eu)?.0 else {
            continue;
        };
        let req = crate::nurbs::b_spline_curve::BoundingBoxRequest {
            normal: true,
            ..Default::default()
        };
        let boxes = trim.calculate_bounding_box(k, &trim.natural_interval(), req, false)?;
        if let Some(bx) = boxes.normal {
            lo = Point2::new(lo.x.min(bx.min().x), lo.y.min(bx.min().y));
            hi = Point2::new(hi.x.max(bx.max().x), hi.y.max(bx.max().y));
        }
    }
    let shift = |value: f64, low: f64, high: f64, period: Option<f64>| match period {
        Some(p) if p > 0.0 && low <= high => value + ((0.5 * (low + high) - value) / p).round() * p,
        _ => value,
    };
    Ok(Point2::new(
        shift(uv.x, lo.x, hi.x, periods.0),
        shift(uv.y, lo.y, hi.y, periods.1),
    ))
}

/// Whether `point` lies within `tol` of `curve` over `interval`. A failing drop is no drop.
fn lies_on(
    k: &Kernel,
    curve: &Curve,
    interval: &Extent1d,
    point: Point3,
    tol: f64,
) -> Result<bool> {
    let drop = curve.drop_point(
        k,
        interval,
        point,
        None,
        tol,
        None,
        SolverOperation::Intersect,
    );
    Ok(ignored(drop)?.is_some_and(|d| d.success))
}

/// Not upstream (#29866): whether `curve` has a corner at `t`, its directions from the left
/// and from the right apart by more than rounding. A direction that cannot be read counts as
/// a corner, as it says nothing sure.
///
/// # Errors
///
/// The kernel's cancellation and unported evaluators.
fn turns_at(k: &Kernel, curve: &Curve, t: f64) -> Result<bool> {
    let mut directions = [Vec3::UNDEF; 2];
    for (direction, from_left) in directions.iter_mut().zip([true, false]) {
        let read = curve
            .evaluate(k, t, 1, from_left, true)
            .and_then(|e| pv(&e, OP_SECTOR))
            .and_then(|at| at[1].unitize());
        *direction = match read {
            Ok(d) => d,
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => return Ok(true),
        };
    }
    let [left, right] = directions;
    Ok(left.distance(right) > EFF_ZERO_SQRT)
}

/// Not upstream: whether `a` and `b` are circles in one plane, one inside the other, that the
/// contact rule takes for touching ([`Ellipse::touch_of_circles`] with the near-miss band `tol` and
/// [`contact_tol_3d`], as the boolean reads two edges' circles). One lies inside the other where
/// their centres are nearer than the larger radius: the contact rule's inside case. A pair whose
/// touch cannot be read is no touch.
///
/// # Errors
///
/// An unported or cancelled call, which the circles' intersection makes none of.
///
/// [`Ellipse::touch_of_circles`]: crate::curve::ellipse::Ellipse::touch_of_circles
fn nested_circles_touch(k: &Kernel, a: &Curve, b: &Curve, tol: f64) -> Result<bool> {
    let (CurveKind::Ellipse(a), CurveKind::Ellipse(b)) = (a.kind(), b.kind()) else {
        return Ok(false);
    };
    let nested =
        a.position().origin().distance(b.position().origin()) < a.x_radius().max(b.x_radius());
    Ok(nested
        && matches!(
            ignored(a.touch_of_circles(b, tol, contact_tol_3d(k)))?,
            Some(Some(_))
        ))
}

/// `SmFace::SectorClassifyCurveOn`: classifies the interval of a curve on face `f`
/// that crosses the face boundary at an edge (both edge uses the same) or a vertex
/// (two neighbouring edge uses of a loop) as inside or outside the face sector the
/// edge uses bound, from the edge use binormals and the curve and edge tangents at the
/// crossing and at growing step-off distances (projected onto the averaged normal at a
/// surface singularity). A doubtful classification is marked a possible problem; with
/// `uv_space_okay` it is then retried by loop containment of UV points stepped along
/// the curve.
///
/// `b` is mutable because the edge use binormals may build missing UV trim curves.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] where upstream dereferences null (an edge use without
/// edge or loop use, an edge without curve, a face without surface, a missing vertex use
/// or mate); `SM_ERR_INVALID_INPUT`
/// ([`QueryFailure::ZeroLengthVector`]) for a zero vector the
/// projection or step-off tangents unitize or measure angles with (`SER`); those of the
/// curve and edge evaluations and of `EvaluateNormalAtSingularity`;
/// [`SolidError::Unported`]: those of `SmEdgeuse::EvaluateBinormal` and a 2D curve on a
/// face whose surface is no B-spline (`curve.crv_on_surf`).
#[allow(clippy::too_many_lines)]
pub fn sector_classify_curve_on(
    k: &Kernel,
    b: &mut Brep,
    f: FaceId,
    input: &SectorClassifyInput<'_>,
) -> Result<SectorClass> {
    let eu1_in = input.eu1;
    let eu2_in = input.eu2;
    let cp_eu1 = eu1_in.edgeuse;
    let cp_eu2 = eu2_in.edgeuse;
    let curve_interval = input.curve_interval;
    let curve_orientation = input.curve_orientation;
    let curve_zone_tol_3d = input.curve_zone_tol_3d;

    // init return values
    let mut res = SectorClass::default();

    // local curve params
    let curve_param = if curve_orientation == OrientType::Same {
        curve_interval.min()
    } else {
        curve_interval.max()
    };

    // work in 3d: when crCurve's domain_dim == 2, use it as an SmCrvOnSurf object to
    // make a 3D curve
    let surf_curve;
    let cp_curve: &Curve = if input.curve.dim() == 2 {
        let surface = face_surface(b, f, OP_SECTOR)?;
        surf_curve = Curve::from(CrvOnSurf::new(
            k,
            input.curve.clone_for_evaluation()?,
            surface.clone_for_evaluation()?,
            None,
            0,
        )?);
        &surf_curve
    } else {
        input.curve
    };

    // set 1st and 2nd Edgeuse orientation
    let eu1_curve_orient = if eu1_in.orientation == eu1::orientation(b, cp_eu1)? {
        OrientType::Same
    } else {
        OrientType::Opposite
    };
    let eu2_curve_orient = if eu2_in.orientation == eu1::orientation(b, cp_eu2)? {
        OrientType::Same
    } else {
        OrientType::Opposite
    };

    // tolerance = sum of edgeuse and curve tolerances
    let xsect_tol = xsect_tol_3d_from_zones(
        k,
        max2(eu1_in.zone_tol_3d, eu2_in.zone_tol_3d),
        curve_zone_tol_3d,
    );

    // init edgeuse params at curve/edge intersection
    let mut new_eu1_param = eu1_in.param;
    let mut new_eu2_param = eu2_in.param;
    let mut new_curve_param = curve_param;
    let edge1 = eu_edge(b, cp_eu1, OP_SECTOR)?;
    let edge2 = eu_edge(b, cp_eu2, OP_SECTOR)?;
    let eu1_curve = edge_curve(b, edge1, OP_SECTOR)?.clone();
    let eu2_curve = edge_curve(b, edge2, OP_SECTOR)?.clone();
    let ivl_eu1 = b.edge(edge1)?.interval;
    let ivl_eu2 = b.edge(edge2)?.interval;

    // detect special case: all curves are lines
    let is_line = |c: &Curve| matches!(c.kind(), CurveKind::Line(_));
    let mut all_lines = is_line(input.curve) && is_line(&eu1_curve) && is_line(&eu2_curve);

    // note if 2 different edges are using the same curve (an edge owns its curve here)
    let single_curve_on_edges = false;

    // singularity points: project onto an averaged normal plane
    let mut projection_plane = Vec3::new(0.0, 0.0, 0.0);
    let mut do_projection = false;

    // when the crossing point is known to mark a surface Singularity
    if input.on_singularity {
        // Trivial case where only one edge comes into singularity
        // all results must be inside
        if eu1::radial(b, cp_eu1)? == Some(cp_eu2) {
            res.inside = true;
            return Ok(res);
        }

        // compute an average surface normal about this point and use that as the
        // reference point to project the binormals and tangents.
        do_projection = true;
        projection_plane = face_surface(b, f, OP_SECTOR)?.evaluate_normal_at_singularity(
            k,
            input.singularity_uv,
            curve_zone_tol_3d,
        )?;

        // Step off each curve by the tolerance/2.0
        new_eu1_param = step_off(
            k,
            &eu1_curve,
            &ivl_eu1,
            eu1_in.param,
            eu1_curve_orient,
            xsect_tol / 2.0,
            xsect_tol / 1000.0,
        )?
        .end_param;
        new_eu2_param = step_off(
            k,
            &eu2_curve,
            &ivl_eu2,
            eu2_in.param,
            eu2_curve_orient,
            xsect_tol / 2.0,
            xsect_tol / 1000.0,
        )?
        .end_param;
        new_curve_param = step_off(
            k,
            cp_curve,
            &curve_interval,
            curve_param,
            curve_orientation,
            xsect_tol / 2.0,
            xsect_tol / 1000.0,
        )?
        .end_param;
    } // end crossing point is a surface singularity point check

    // Locals for stepping
    let mut done = false;
    let mut inside = false;
    let mut count: u32 = 0;
    let mut step_off_distance = 0.0;
    let mut min_dist = crate::math::BIG_DOUBLE;
    let mut first_max_dist = crate::math::BIG_DOUBLE;
    let mut inside_last = false;
    // where the later rounds' secants start: the first edge use's end (`sFirstPnt1`), and for
    // the second edge use and the curve their own ends where those touch it inside or round it
    // ([`nested_circles_touch`])
    let mut first_pnt1 = Vec3::UNDEF;
    let mut first_pnt2 = Vec3::UNDEF;
    let mut first_curve_pnt = Vec3::UNDEF;

    // until the classification is complete
    while !done {
        // assume upcoming classification is good
        done = true;

        // get pEU1 pos, tang, and binorm
        let use_3d_only = !input.uv_space_okay; // was FALSE [B462]
        let bin1_eval = match evaluate_binormal(k, b, cp_eu1, new_eu1_param, use_3d_only) {
            Ok(v) => v,
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => {
                res.possible_problem = true;
                res.problem = ClassifyProblem::UnresolvedClassification;
                return Ok(res); // Note, SER would cause failure of an entire MergeCurveOnSurface().
            }
        };
        let pnt1 = bin1_eval.point;
        let mut bin1 = bin1_eval.binormal;
        let mut tan1 = bin1_eval.tangent;

        if count == 0 {
            first_pnt1 = pnt1;
        }
        // Note: use the passed-in EU orientation here, because EvaluateBinormal() has
        // already flipped tangent according to the EU's own orientation.
        if eu1_in.orientation == OrientType::Opposite {
            tan1 = -tan1;
        }
        let save_tan1 = tan1;

        // get pEU2 position and tangent
        let mut eu2_pv = pv(
            &eu2_curve.evaluate(k, new_eu2_param, 1, true, true)?,
            OP_SECTOR,
        )?;
        // Note: use the composite orientation here.
        if eu2_curve_orient == OrientType::Opposite {
            eu2_pv[1] = -eu2_pv[1];
        }
        let save_tan2 = eu2_pv[1];

        // get curve position and tangent
        let mut curve_pv = pv(
            &cp_curve.evaluate(k, new_curve_param, 1, true, true)?,
            OP_SECTOR,
        )?;
        if curve_orientation == OrientType::Opposite {
            curve_pv[1] = -curve_pv[1];
        }

        // Low work: if both binormals generally line up with each other, and they're
        // generally the same or opposite to the curve tangent, we can call it good.
        // [230227_crease]
        match evaluate_binormal(k, b, cp_eu2, new_eu2_param, use_3d_only) {
            Ok(bin2_eval) => {
                if curve_pv[1].unitize().is_ok() {
                    let dot1 = bin1.dot(curve_pv[1]);
                    let dot2 = bin2_eval.binormal.dot(curve_pv[1]);
                    if dot1 > 0.1 && dot2 > 0.1 {
                        res.inside = true;
                        return Ok(res);
                    }
                    if dot1 < -0.1 && dot2 < -0.1 {
                        res.inside = false;
                        return Ok(res);
                    }
                }
            }
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => {}
        }

        // Only use bAllLines optimization when all EndPoints are close together.
        if count == 0 {
            // let dFirstMaxDist = max distance between edgeuse and curve endPoints
            first_max_dist = max2(pnt1.distance(eu2_pv[0]), pnt1.distance(curve_pv[0]));

            // turn off optimization when endPoint tolerances are large
            if all_lines && first_max_dist > curve_zone_tol_3d / 1000.0 {
                all_lines = false;
            }

            // Not upstream: at a vertex, the second edge use's secants and the curve's run from
            // their own ends where their circles and the first edge use's are nested and touch by
            // the contact rule. The rule takes two such circles that overlap past touching by up
            // to the contact tolerance for touching at one point, and on either side of it they
            // stay within that tolerance of each other over a long arc, so their ends at a vertex
            // there lie up to that tolerance apart. Read from the first end, as upstream reads all
            // three, that offset leans a secant to the side the overlap is on, and two nested
            // circles part too slowly for the steps to get past it: a hole a hair wider than a
            // pocket and 4e-5 beside it was read inside the pocket's rim at the vertex, the rim
            // stayed outside the hole's circle in the face the circle split, and the cut kept the
            // pocket's wall and floor (tangency-labs/solidcraft#42187). Two circles touching from
            // outside part as fast as their curvatures add and keep the first end: read from their
            // own ends, two equal cylinders a hair from tangent, with a seam just beside the
            // touch, found a sector for a rim that has none, and the cut lost its body
            // (tangency-labs/solidcraft#37969's test).
            let at_vertex = cp_eu1 != cp_eu2;
            first_pnt2 = if at_vertex && nested_circles_touch(k, &eu1_curve, &eu2_curve, xsect_tol)?
            {
                eu2_pv[0]
            } else {
                first_pnt1
            };
            first_curve_pnt =
                if at_vertex && nested_circles_touch(k, &eu1_curve, cp_curve, xsect_tol)? {
                    curve_pv[0]
                } else {
                    first_pnt1
                };
        } // end large endPoint tolerance check

        // when asked - project binormal and all tangents vectors onto single projection
        // plane
        if do_projection {
            tan1 = project(projection_plane, tan1);
            bin1 = project(projection_plane, bin1);
            eu2_pv[1] = project(projection_plane, eu2_pv[1]);
            curve_pv[1] = project(projection_plane, curve_pv[1]);

            tan1 = unitize_ser(tan1, OP_SECTOR)?;
            bin1 = unitize_ser(bin1, OP_SECTOR)?;
            eu2_pv[1] = unitize_ser(eu2_pv[1], OP_SECTOR)?;
            curve_pv[1] = unitize_ser(curve_pv[1], OP_SECTOR)?;
        } // end DoProjection check

        // after the first iteration - compute tangents with position differences.
        if count > 0 {
            // get EU1 tangent   = sPnt1      - sFirstPnt1
            // get EU2 tangent   = sPnt2      - sFirstPnt1 (or its own end, above)
            // get Curve tangent = CurvePoint - sFirstPnt1 (or its own end, above)
            tan1 = pnt1 - first_pnt1;
            eu2_pv[1] = eu2_pv[0] - first_pnt2;

            // let CurveTangent = ( sCurvePV[0] - sFirstPnt1 ) unless that vector opposes
            // the computed CurveTangent direction.
            let tmp_v = curve_pv[0] - first_curve_pnt;
            if tmp_v.dot(curve_pv[1]) > 0.0 {
                curve_pv[1] = tmp_v;
            }

            // Skip this case if any of the tangent vectors are zero length after
            // increasing the stepOffDistance
            if tan1.length_squared() < EFF_ZERO_SQ
                || eu2_pv[1].length_squared() < EFF_ZERO_SQ
                || curve_pv[1].length_squared() < EFF_ZERO_SQ
            {
                done = count >= MAX_STEP_OFF_ROUNDS;
                count += 1;
                step_off_distance = if count == 1 {
                    xsect_tol
                } else if count == 2 {
                    xsect_tol * 2.0
                } else {
                    4.0 * step_off_distance
                };
                continue;
            }

            // unitize the tangents
            tan1 = unitize_ser(tan1, OP_SECTOR)?;
            eu2_pv[1] = unitize_ser(eu2_pv[1], OP_SECTOR)?;
            curve_pv[1] = unitize_ser(curve_pv[1], OP_SECTOR)?;

            // when requested, project tangents to ProjectionPlane
            if do_projection {
                tan1 = project(projection_plane, tan1);
                eu2_pv[1] = project(projection_plane, eu2_pv[1]);
                curve_pv[1] = project(projection_plane, curve_pv[1]);

                tan1 = unitize_ser(tan1, OP_SECTOR)?;
                eu2_pv[1] = unitize_ser(eu2_pv[1], OP_SECTOR)?;
                curve_pv[1] = unitize_ser(curve_pv[1], OP_SECTOR)?;
            }

            // save min distance between EU1, EU2, and Curve sample points
            let diff1 = pnt1.distance(eu2_pv[0]);
            let diff2 = pnt1.distance(curve_pv[0]);
            let diff3 = eu2_pv[0].distance(curve_pv[0]);
            min_dist = min3(diff1, diff2, diff3);
        } // end after first iteration check

        // The curve has to leave along the face to be placed in a sector: the face's normal is
        // `tan1 x bin1`, and a tangent with a part in the face has a direction there. A tangent
        // square to the face has none, and rounding in an edge's tangent can read it as inside
        // either way (#40957, #41101: a chamfer 1e-4 larger than the step beside its edge, whose
        // short end runs square to the step's face from its corner).
        let ten_deg = 10.0 * PI / 180.0;
        let angle_tol = crate::geom::tol::ANG_TOL_RAD;
        let (along_face, square_to_face) = match (tan1.cross(bin1).unitize(), curve_pv[1].unitize())
        {
            (Ok(normal), Ok(t)) => {
                let approach = normal.dot(t).abs();
                (approach < det::sin(ten_deg), approach > det::cos(angle_tol))
            }
            _ => (false, false),
        };

        // classify curve's tangent as in (or on) sector defined by EU1 and EU2 tangents
        inside = !square_to_face && curve_pv[1].is_inside_sector(tan1, bin1, eu2_pv[1]);

        // when forced to high iteration classifications and they toggle - note a
        // possible problem
        if count > 0 && inside != inside_last {
            res.possible_problem = true;
            res.problem = if res.problem == ClassifyProblem::None {
                ClassifyProblem::ToggledClassification
            } else {
                ClassifyProblem::SeesawClassification
            };
        }
        inside_last = inside;

        // compute angles between tangent vectors
        //  when any tangent vectors are zero length - set all angles to zero
        let (ang_eu1_eu2, ang_eu1_curve, ang_eu2_curve) = if curve_pv[1].length_squared()
            > EFF_ZERO_SQ
            && eu2_pv[1].length_squared() > EFF_ZERO_SQ
            && tan1.length_squared() > EFF_ZERO_SQ
        {
            (
                angle_ser(tan1, eu2_pv[1], OP_SECTOR)?,
                angle_ser(tan1, curve_pv[1], OP_SECTOR)?,
                angle_ser(eu2_pv[1], curve_pv[1], OP_SECTOR)?,
            )
        } else {
            (0.0, 0.0, 0.0)
        };

        // If the sector is too small then we can't classify it as inside. Not upstream
        // (#10564): the sector runs from EU1's tangent towards its binormal up to EU2's, so two
        // tangents a hair apart bound either a sliver (EU2 leaning to the binormal's side) or
        // all the turn but one (leaning away: the material round the tip of a sketch's sliver
        // notch), which upstream's unsigned angle took for a sliver and read as outside from
        // every direction. Only a decisive lean away is the turn: against the binormal's part
        // square to EU1's tangent (after the first round the tangent is a secant, no longer
        // square to the binormal), the lean must pass the rounding floor and half the angle's
        // sine (for tangents in one plane it is the whole sine); collinear tangents, rounding
        // and tangents out of that plane keep upstream's reading.
        let reflex = match (tan1.unitize(), eu2_pv[1].unitize()) {
            (Ok(t1), Ok(t2)) => (bin1 - t1 * bin1.dot(t1)).unitize().is_ok_and(|square| {
                let lean = square.dot(t2);
                lean < -EFF_ZERO && lean < -0.5 * det::sin(ang_eu1_eu2)
            }),
            _ => false,
        };
        if ang_eu1_eu2 < EFF_ZERO_SQRT * 1000.0 && !reflex {
            inside = false;
        }

        // were mostly done - unless on the first pass (away from a common point), or if any
        // of the angles between tangents are less than 10 degrees, or if the dMinDist is
        // less than tolerance
        let tol_factor = 20.0; // 2.0 is too small [B606 x-hatch] (But 50 is too big: prog_test)
        let two_deg = 2.0 * PI / 180.0;
        // Not upstream (#29866): where the edge uses and the curve leave one point, their
        // tangents there bound the sector and place the curve in it exactly. Upstream
        // stepped on from that first reading whatever the angles, up to samples 20
        // tolerances apart: past a small circle's half turn, or off the end of a short
        // edge onto a cone's apex, where the samples say nothing about the crossing. A
        // block's underside cut a cone 1.05e-4 under its apex in a circle 1.575e-4 wide;
        // the step of 1.6e-4 put the circle's end in the other sector, and the tip lost its
        // seam. One point is judged at the default tolerance where the curve's is looser: a
        // tolerance as wide as the face calls points across the whole face one, and the
        // tangents at them bound no sector.
        let one_point = curve_zone_tol_3d.min(crate::geom::tol::ZONE_TOL_3D) / 1000.0;
        // A curve that turns there has two tangents, and the one read may be that of the
        // span past the crossing (for a use that ends there): such a reading is stepped off,
        // as upstream.
        let at_crossing = count == 0
            && !input.on_singularity
            && first_max_dist < one_point
            && along_face
            && !turns_at(k, cp_curve, curve_param)?
            && !turns_at(k, &eu1_curve, eu1_in.param)?
            && !turns_at(k, &eu2_curve, eu2_in.param)?;
        if (count == 0 && !at_crossing)
            || ang_eu1_eu2 < ten_deg
            || ang_eu1_curve < ten_deg
            || ang_eu2_curve < ten_deg
            || min_dist < xsect_tol * tol_factor
        {
            // end criteria: after 2nd iteration, Sample Distances are large compared to
            // tolerance
            if min_dist > xsect_tol * tol_factor && count > 2 {
                break;
            }

            // end criteria: Sectoring a single edge with no small angles between edge
            // and curve or a large sector. Not upstream (#16877): after the first round the
            // tangents are secants from the crossing to the stepped-off points, and they
            // say which side the curve takes only once those points are more than the
            // intersection tolerance apart. Closer than that, a curve that runs a hair
            // inside a tangent edge (a line δ inside a circle it touches, δ below the
            // tolerance) turns its secant δ/s off the edge's, past 2° at a step of a
            // tolerance, and reads inside a face it only touches. The steps go on until the
            // samples part, as the sector test near tangency does (docs/booleans.md §4.2).
            if (cp_eu1 == cp_eu2
                || (count == 0
                    && first_max_dist < curve_zone_tol_3d / 1000.0
                    && is_between(ang_eu1_eu2, 178.0 * PI / 180.0, 182.0 * PI / 180.0)))
                && (count == 0 || min_dist > xsect_tol)
                && ang_eu1_eu2 > two_deg
                && ang_eu1_curve > two_deg
                && ang_eu2_curve > two_deg
            {
                // Edge Sectoring - use the latest values
                inside = curve_pv[1].is_inside_sector(tan1, bin1, eu2_pv[1]);
                break;
            }

            // end criteria: All Lines - always done
            if all_lines {
                break;
            }

            // prepare for another iteration
            count += 1;
            if count < MAX_STEP_OFF_ROUNDS {
                done = false;
            } else if !res.possible_problem {
                res.possible_problem = true;
                res.problem = ClassifyProblem::UnresolvedClassification;
            }

            // increase StepOffDistance
            step_off_distance = if count == 1 {
                xsect_tol
            } else if count == 2 {
                xsect_tol * 2.0
            } else {
                4.0 * step_off_distance
            };

            // compute dNewEU1Param for point StepOffDistance from EU1 end
            let s1 = step_off(
                k,
                &eu1_curve,
                &ivl_eu1,
                eu1_in.param,
                eu1_curve_orient,
                step_off_distance,
                xsect_tol / 1000.0,
            )?;
            new_eu1_param = s1.end_param;

            // if we run out of Edgeuse1 and angles are small
            if s1.clamped && (ang_eu1_eu2 < ten_deg || ang_eu1_curve < ten_deg) {
                // flag a possible problem - and quit using current classification
                res.possible_problem = true;
                res.problem = ClassifyProblem::ShortSectorEdgeuse1;
                done = true;
            }

            // compute dNewEU2Param for point StepOffDistance from EU2 end
            let s2 = step_off(
                k,
                &eu2_curve,
                &ivl_eu2,
                eu2_in.param,
                eu2_curve_orient,
                step_off_distance,
                xsect_tol / 1000.0,
            )?;
            new_eu2_param = s2.end_param;

            // if we run out of Edgeuse2 and angles are small
            if s2.clamped && (ang_eu1_eu2 < ten_deg || ang_eu2_curve < ten_deg) {
                res.possible_problem = true;
                res.problem = ClassifyProblem::ShortSectorEdgeuse2;
                done = true;
            }

            // compute dNewCurveParam for point StepOffDistance from Curve end
            let sc = step_off(
                k,
                cp_curve,
                &curve_interval,
                curve_param,
                curve_orientation,
                step_off_distance,
                xsect_tol / 1000.0,
            )?;
            new_curve_param = sc.end_param;

            // if we run out of Curve
            if sc.clamped {
                res.possible_problem = true;
                res.problem = ClassifyProblem::ShortInterval;
                done = true;
            }
        } // end first case, small tangent angle, or small sample point distance check

        // This should catch the case where we have a discontinuous curve with a large
        // angle between the segments.
        if single_curve_on_edges
            && save_tan1.length_squared() > EFF_ZERO_SQ
            && save_tan2.length_squared() > EFF_ZERO_SQ
        {
            let tan_ang = angle_ser(save_tan1, save_tan2, OP_SECTOR)?;
            if tan_ang < deg2rad(120.0) {
                inside = curve_pv[1].dot(bin1) > 0.0;
                break;
            }
        }
    } // end while !bDone

    // set output
    res.inside = inside;

    // under normal operation - all done
    if !res.possible_problem || !input.uv_space_okay {
        // SmLoop::ContainsUVPoint() requires uv trim curves.
        return Ok(res);
    }

    //====================================
    // PART 2: When there might be a problem: get a uv point slightly into the curve
    // (start at 2*tol and move along), then use SmLoop::ContainsUVPoint().

    // Do not use this next classification approach when either edge is connected
    // multiply to the face
    if topo_edge::number_face_occurances(b, edge1, Some(f))? != 1
        || topo_edge::number_face_occurances(b, edge2, Some(f))? != 1
    {
        // live with the current classification - don't classify against the loop
        return Ok(res);
    }

    // Get a point on the curve close to the vertex, and classify its uv surface
    // parameter against the Loop. Start very near the vertex and move away, until a
    // good classification is found.
    let curve_pv = pv(
        &cp_curve.evaluate(k, curve_param, 1, true, true)?,
        OP_SECTOR,
    )?;
    let deriv_len = curve_pv[1].length();

    let mut step_off_dist = 2.0 * xsect_tol;
    let mut curve_step_off_param;

    // Get the uv of the vertexuse, to use as a guess for dropping to the curve-offset
    // point.
    let vtxuse = if eu1_in.orientation == OrientType::Same {
        eu1::vertexuse(b, cp_eu1)?
    } else if eu2_in.orientation == OrientType::Same {
        eu1::vertexuse(b, cp_eu2)?
    } else {
        let mate = eu1::mate(b, cp_eu1)?.ok_or_else(|| null(OP_SECTOR, "edge use without mate"))?;
        eu1::vertexuse(b, mate)?
    }
    .ok_or_else(|| null(OP_SECTOR, "edge use without vertex use"))?;

    let mut guess_uv = match vertexuse::compute_uv_point(k, b, vtxuse, true) {
        Ok(uv) => uv,
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Err(_) => return Ok(res), // just revert to old behavior.
    };

    // Not upstream (tangency-labs/solidcraft#22578): the loop says whether a point lies in
    // the face, not in which of its sectors at the vertex. Where the face meets the vertex in
    // more than one sector at different UV points (the vertex where its seam ends on its
    // boundary, a period apart), a point the loop holds is in this sector only when it lies
    // nearer this vertex use's UV point than every other's; nearer another's, it is in that
    // sector. Read by the loop alone, the first sector tried took any curve into the face: a
    // curve leaving a cone's seam vertex along its rim was put into the cusp between the rim
    // and the curve leaving the other way, and the face piece the two curves cut off took the
    // rim with it. With two sectors at one UV point the loop cannot tell them apart, and the
    // sector's own reading stands.
    let sector_uv = guess_uv;
    let others = if cp_eu1 == cp_eu2 {
        Vec::new()
    } else {
        match other_sector_uvs(k, b, vtxuse)? {
            Some(uvs) => uvs,
            None => return Ok(res),
        }
    };
    let own_reading = res;

    // Some surface info:
    let srf_domain = face_surface(b, f, OP_SECTOR)?.natural_uv_domain_with_nurb(k)?;
    let lu1 = eu1::loopuse(b, cp_eu1)?.ok_or_else(|| null(OP_SECTOR, "edge use not in a loop"))?;
    let loop1 = b
        .loopuse(lu1)?
        .loop_
        .ok_or_else(|| null(OP_SECTOR, "loop use without loop"))?;

    // Loop, moving out from the curve start point.
    done = false;
    let mut rounds: u32 = 0;
    let mut crv_pt = Vec3::UNDEF;
    while !done {
        rounds += 1;
        if rounds > MAX_UV_STEP_OFF_ROUNDS {
            return Err(null(
                OP_SECTOR,
                "UV step-off did not leave the curve interval",
            ));
        }

        // Step along the curve.
        if deriv_len > EFF_ZERO {
            let mut delta_t = step_off_dist / deriv_len;
            if curve_orientation == OrientType::Opposite {
                delta_t *= -1.0;
            }
            curve_step_off_param = curve_param + delta_t;

            if !curve_interval.contains_value(curve_step_off_param, 0.0) {
                done = true;
                curve_step_off_param = curve_interval.clamp_value(curve_step_off_param);
            }
        } else {
            // in case curve is singular at end.
            let s = step_off(
                k,
                cp_curve,
                &curve_interval,
                curve_param,
                curve_orientation,
                step_off_dist,
                xsect_tol / 1000.0,
            )?;
            curve_step_off_param = s.end_param;
            if s.clamped {
                done = true;
            }
        }

        // (status ignored upstream: the point keeps its last value)
        if let Some(p) = ignored(cp_curve.evaluate_point(k, curve_step_off_param))? {
            crv_pt = p;
        }

        // Get surface uv for the stepped-off curve point.
        let drop = match face_surface(b, f, OP_SECTOR)?
            .drop_point::<crate::surface::surface::p4::NoObject>(
                k,
                crv_pt,
                &srf_domain,
                &DropPointOptions {
                    guess_uv: Some(guess_uv),
                    ..DropPointOptions::default()
                },
            ) {
            Ok(d) => d,
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => return Ok(res), // just revert to old behavior.
        };
        let step_uv = drop.result_uv;

        // (Move the guess for the next step.)
        guess_uv = step_uv;

        // See if we can get a good reading from this uv position.
        let c = contains_uv_point(k, b, loop1, None, step_uv, xsect_tol)?;
        let mut cont = c.containment;

        // If it's inside, but the loop is backwards, that's really the outside.
        if cont == PointContainment::Inside && c.orientation == OrientType::Opposite {
            cont = PointContainment::Outside;
        }

        let mut reading = None;
        if cont == PointContainment::Inside && c.orientation == OrientType::Same {
            let own = step_uv.distance(sector_uv);
            let nearest_other = others
                .iter()
                .map(|uv| step_uv.distance(*uv))
                .fold(f64::INFINITY, f64::min);
            if nearest_other == own {
                return Ok(own_reading);
            }
            reading = Some(own < nearest_other);
        } else if cont == PointContainment::Outside {
            // The face lies on the left of its loops, so a point that a hole (an inner
            // loop measured clockwise) does not wind around is in the face, provided
            // the outer loop winds it and no other hole does
            // ([`holds_point_beside_hole`]). `ContainsUVPoint` gives such a point no
            // orientation, and upstream takes it for outside the face, so a curve
            // leaving a vertex of a hole into the face was classified out of it. Every
            // other reading keeps upstream's: outside. (`compute_loop_orientation` runs
            // once per such reading.)
            // (A loop whose place in the face cannot be read is taken for the outer.)
            let mut held = false;
            let inner = matches!(loopuse::is_outer_loop(b, loop1), Ok(false));
            if c.orientation != OrientType::Opposite && inner {
                let loop_orientation = match crate::topology::face::p3::compute_loop_orientation(
                    k, b, f, loop1, None, false,
                ) {
                    Ok(o) => o,
                    Err(e) if e.is_unported_or_cancelled() => return Err(e),
                    Err(_) => OrientType::Unknown,
                };
                held = loop_orientation == OrientType::Opposite
                    && match holds_point_beside_hole(k, b, f, loop1, step_uv, xsect_tol) {
                        Ok(h) => h,
                        Err(e) if e.is_unported_or_cancelled() => return Err(e),
                        Err(_) => false,
                    };
            }
            reading = Some(held);
        }

        // Not upstream (#21178): `ContainsUVPoint` resolves an edge only to its own tolerance,
        // so a side read within the curve's intersection tolerance of an edge proves nothing.
        if let Some(inside) = reading {
            res.inside = inside;
            if !lies_on(k, &eu1_curve, &ivl_eu1, crv_pt, xsect_tol)?
                && !lies_on(k, &eu2_curve, &ivl_eu2, crv_pt, xsect_tol)?
            {
                res.possible_problem = false;
                res.problem = ClassifyProblem::None;
                return Ok(res);
            }
        }

        // Otherwise, try again with a bigger stepoff.
        step_off_dist *= 2.0;
    } // end while stepping along curve.

    Ok(res)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::curve::line::BoundedLineOptions;
    use crate::intersect::point_class::ClassObjectKind;
    use crate::nurbs::b_spline_curve::BSplineCurve;
    use crate::nurbs::b_spline_surface::BSplineSurface;
    use crate::nurbs::crv_basic::Curve as NurbCurve;
    use crate::nurbs::math::{CPoint, NOW};
    use crate::nurbs::srf_basic::Surface as NurbSurface;
    use crate::primitive::api_trim_ops::trim_surface_with_3d_curves;
    use crate::surface::plane::Plane;
    use crate::topology::face::p4::{find_vertex_sector, FindVertexSectorArgs, VertexSector};
    use crate::topology::{
        Edge, Edgeuse, EdgeuseOwner, Face, Faceuse, FaceuseId, Loop, Loopuse, LoopuseId,
        LoopuseStart, Vertex, VertexId, Vertexuse, VertexuseId, VertexuseOwner,
    };

    /// A unit-square planar face over `[0, 1]^2` (lifted to `z`) with UV trim lines.
    fn square(b: &mut Brep, z: f64) -> FaceId {
        let s = b.add_shell().unwrap();
        let o = Point3::new(0.0, 0.0, z);
        let dom = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let plane = Plane::new(o, Vec3::X, Vec3::Y, Vec2::new(1.0, 1.0), &dom);
        let f = b
            .add_face_record(Face {
                surface: Some(Surface::from(plane)),
                faceuse: Some(FaceuseId::from_index(0)),
                uv_domain: dom,
                tolerance: 1e-6,
                ..Face::new(s)
            })
            .unwrap();
        let corners = [(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)];
        for &(x, y) in &corners {
            b.add_vertex_record(Vertex {
                point: Point3::new(x, y, z),
                tolerance: 1e-6,
                ..Vertex::default()
            })
            .unwrap();
        }
        b.add_faceuse_record(Faceuse {
            shell: Some(s),
            face: Some(f),
            mate: None,
            orientation: OrientType::Same,
            loopuses: vec![LoopuseId::from_index(0)],
            ..Faceuse::default()
        })
        .unwrap();
        b.add_loopuse_record(Loopuse {
            faceuse: Some(FaceuseId::from_index(0)),
            loop_: Some(LoopId::from_index(0)),
            mate: None,
            start: LoopuseStart::Edgeuse(Some(EdgeuseId::from_index(0))),
            ..Loopuse::default()
        })
        .unwrap();
        b.add_loop_record(Loop {
            face: f,
            edges: Vec::new(),
            loopuse: Some(LoopuseId::from_index(0)),
        })
        .unwrap();
        for i in 0..4u32 {
            let (x0, y0) = corners[i as usize];
            let (x1, y1) = corners[((i + 1) % 4) as usize];
            let unit = Extent1d::from_min_max(0.0, 1.0);
            let line = |a: Point3, c: Point3, dim: u64| {
                Curve::from(Line::bounded(
                    a,
                    c - a,
                    &unit,
                    &BoundedLineOptions {
                        dim,
                        ..BoundedLineOptions::default()
                    },
                ))
            };
            b.add_edge_record(Edge {
                vertices: [VertexId::from_index(i), VertexId::from_index((i + 1) % 4)],
                edgeuses: vec![EdgeuseId::from_index(i)],
                interval: Extent1d::from_min_max(0.0, 1.0),
                tolerance: 1e-6,
                curve: Some(line(Point3::new(x0, y0, z), Point3::new(x1, y1, z), 3)),
            })
            .unwrap();
            b.add_edgeuse_record(Edgeuse {
                edge: Some(EdgeId::from_index(i)),
                owner: EdgeuseOwner::Loopuse(Some(LoopuseId::from_index(0))),
                ccw: Some(EdgeuseId::from_index((i + 1) % 4)),
                cw: Some(EdgeuseId::from_index((i + 3) % 4)),
                vertexuse: Some(VertexuseId::from_index(i)),
                orientation: OrientType::Same,
                uv_trim_curve: Some(line(Point3::new(x0, y0, 0.0), Point3::new(x1, y1, 0.0), 2)),
                ..Edgeuse::default()
            })
            .unwrap();
            b.add_vertexuse_record(Vertexuse {
                vertex: Some(VertexId::from_index(i)),
                owner: VertexuseOwner::Edgeuse(Some(EdgeuseId::from_index(i))),
                ..Vertexuse::default()
            })
            .unwrap();
        }
        f
    }

    #[test]
    fn tight_box_of_a_plane_face_is_its_edges_box() {
        let k = Kernel::default();
        let mut b = Brep::new();
        let f = square(&mut b, 2.0);
        let bx = calculate_tight_bounding_box(&k, &b, f).unwrap();
        assert_eq!(bx.min(), Point3::new(0.0, 0.0, 2.0));
        assert_eq!(bx.max(), Point3::new(1.0, 1.0, 2.0));
    }

    /// A bicubic height field over `[-20, 20]^2` (eight uniform spans each way, control
    /// points at their Greville abscissae, so its parameters are `x` and `y`). Control
    /// point `(5, 5)` has height 9, whose basis function is 2/3 at its middle; control
    /// point `(0, 0)` has height `corner`, nonzero on `[-20, -15)` each way only.
    fn crowned_height_field(corner: f64) -> Surface {
        let n = 11;
        // Unique knots -20, -15, ..., 20 with end multiplicity 4 (cubic).
        let mut knots = vec![-20.0; 4];
        knots.extend((1..8).map(|k| -20.0 + 5.0 * f64::from(k)));
        knots.extend([20.0; 4]);
        let greville: Vec<f64> = (0..n)
            .map(|i| (knots[i + 1] + knots[i + 2] + knots[i + 3]) / 3.0)
            .collect();
        let net: Vec<Vec<CPoint>> = (0..n)
            .map(|i| {
                (0..n)
                    .map(|j| {
                        let z = match (i, j) {
                            (5, 5) => 9.0,
                            (0, 0) => corner,
                            _ => 0.0,
                        };
                        CPoint::new(greville[i], greville[j], z, NOW)
                    })
                    .collect()
            })
            .collect();
        let nurb = NurbSurface::new(net, 3, 3, knots.clone(), knots).unwrap();
        Surface::from(BSplineSurface::from_nurb(nurb, false))
    }

    /// The tight box of the crowned height field trimmed to the square `[-10, 10]^2` (its
    /// loop is four lines on `z = 0`).
    fn crowned_trimmed_face_box(corner: f64) -> Extent3d {
        let (k, b, f) = crowned_trimmed_face(corner);
        calculate_tight_bounding_box(&k, &b, f).unwrap()
    }

    /// The kernel, B-rep and face of [`crowned_trimmed_face_box`].
    fn crowned_trimmed_face(corner: f64) -> (Kernel, Brep, FaceId) {
        let mut k = Kernel::default();
        let interval = Extent1d::from_min_max(0.0, 1.0);
        let corners = [(-10.0, -10.0), (10.0, -10.0), (10.0, 10.0), (-10.0, 10.0)];
        let curves = (0..4)
            .map(|i| {
                let (x0, y0) = corners[i];
                let (x1, y1) = corners[(i + 1) % 4];
                Curve::from(
                    Line::create_line_segment(
                        3,
                        Point3::new(x0, y0, 0.0),
                        Point3::new(x1, y1, 0.0),
                        Some(&interval),
                    )
                    .unwrap(),
                )
            })
            .collect();
        let b = trim_surface_with_3d_curves(&mut k, crowned_height_field(corner), &[4], curves)
            .unwrap();
        let faces = crate::topology::brep::p1::faces(&b, None).unwrap();
        assert_eq!(faces.len(), 1);
        (k, b, faces[0])
    }

    /// WR-588 (#1799): the trimmed face rises to 4 at its middle, where its surface's
    /// global maximum (50 at the corner outside the trim) is not inside the face.
    #[test]
    fn tight_box_finds_a_trimmed_faces_peak_when_the_surface_peaks_outside() {
        let bx = crowned_trimmed_face_box(50.0);
        assert!((bx.max().z - 4.0).abs() <= 1e-9, "z max {}", bx.max().z);
        assert!((bx.min().z - 0.0).abs() <= 1e-9, "z min {}", bx.min().z);
        assert!((bx.min().x + 10.0).abs() <= 1e-9 && (bx.max().x - 10.0).abs() <= 1e-9);
        assert!((bx.min().y + 10.0).abs() <= 1e-9 && (bx.max().y - 10.0).abs() <= 1e-9);
    }

    /// A face on `surface` over `dom` made by `MakeFaceWithCurves` from one UV loop through
    /// `corners` (counter-clockwise), each side a line.
    fn face_from_uv_polygon(
        k: &mut Kernel,
        surface: Surface,
        dom: &Extent2d,
        corners: &[(f64, f64)],
    ) -> (Brep, FaceId) {
        use crate::nurbs::b_spline_curve::BSplineCurve;
        use crate::topology::brep::p2::ArenaNotifyState;
        use crate::topology::brep::p7::{make_face_with_curves, FaceCurvesInput};
        use crate::topology::brep_cache::{arena_identity, CacheObject};
        let at = |(u, v): (f64, f64)| Point3::new(u, v, 0.0);
        let n = corners.len();
        let uv = (0..n)
            .map(|i| {
                Curve::from(
                    BSplineCurve::create_line_segment(2, at(corners[i]), at(corners[(i + 1) % n]))
                        .unwrap(),
                )
            })
            .collect();
        let input = FaceCurvesInput {
            loops: vec![n],
            curves_3d: None,
            uv_curves: Some(uv),
            orientations: vec![OrientType::Same; n],
            loop_points: Vec::new(),
        };
        let mut b = Brep::new_with_infinite_region().unwrap();
        let region = b.infinite_region();
        let made = {
            let mut state = ArenaNotifyState::new(&b);
            let this_face = |face| arena_identity(CacheObject::Face(face));
            let mut env = state.env(None);
            make_face_with_curves(
                k,
                &mut b,
                region,
                input,
                surface,
                dom,
                OrientType::Same,
                None,
                &this_face,
                &mut env,
            )
            .unwrap()
        };
        (b, made.face.unwrap())
    }

    /// The height field `z = t(u) g(v)` over the unit square (`x = u`, `y = v`) of #16356's
    /// tests: a tent `t` (degree 1, 0 at u = 0 and 1, 1 at the C0 knot u = 1/2) and a quintic
    /// `g` with control values `g`, trimmed to the polygon `corners` (counter-clockwise).
    /// Returns the box top of the face.
    fn ridge_face_top(g: [f64; 6], corners: &[(f64, f64)]) -> f64 {
        let tent = [0.0, 1.0, 0.0];
        let net: Vec<Vec<CPoint>> = (0..3)
            .map(|i| {
                (0..6)
                    .map(|j| {
                        let (x, y) = (0.5 * f64::from(i as u8), f64::from(j as u8) / 5.0);
                        CPoint::new(x, y, tent[i] * g[j], NOW)
                    })
                    .collect()
            })
            .collect();
        let knots_u = vec![0.0, 0.0, 0.5, 1.0, 1.0];
        let knots_v = vec![0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0, 1.0, 1.0];
        let nurb = NurbSurface::new(net, 1, 5, knots_u, knots_v).unwrap();
        let surface = Surface::from(BSplineSurface::from_nurb(nurb, false));
        let mut k = Kernel::default();
        let dom = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let (b, f) = face_from_uv_polygon(&mut k, surface, &dom, corners);
        calculate_tight_bounding_box(&k, &b, f).unwrap().max().z
    }

    /// #37200: a face that touches a plane along slanted trims is boxed to that plane. Over the
    /// triangle with barycentric coordinates `a, b, c` the height field is
    /// `27 (27 a b c)^2`: 27 at the triangle's centre, where `a b c` is greatest (1/27), and zero
    /// with its slope along every side, never below. Its control points pass the plane in
    /// every cell on a side, so the search reaches its cell limit, and the cells it had left
    /// counted with bounds far below the plane.
    #[test]
    fn a_face_that_touches_a_plane_along_slanted_trims_is_boxed_to_it() {
        const N: usize = 6;
        // Polynomials in u and v, `[i][j]` the factor of `u^i v^j`.
        type Poly = [[f64; N + 1]; N + 1];
        let corners = [(0.1, 0.1), (0.9, 0.2), (0.4, 0.9)];
        let times = |a: &Poly, b: &Poly| {
            let mut out: Poly = [[0.0; N + 1]; N + 1];
            for (i, j, k, l) in
                (0..=N)
                    .flat_map(|i| (0..=N).map(move |j| (i, j)))
                    .flat_map(|(i, j)| {
                        (0..=N - i).flat_map(move |k| (0..=N - j).map(move |l| (i, j, k, l)))
                    })
            {
                out[i + k][j + l] += a[i][j] * b[k][l];
            }
            out
        };
        let mut root: Poly = [[0.0; N + 1]; N + 1];
        root[0][0] = 27.0;
        for i in 0..3 {
            let ((x0, y0), (x1, y1), (x2, y2)) =
                (corners[i], corners[(i + 1) % 3], corners[(i + 2) % 3]);
            // zero along the side from corner 0 to corner 1, one at corner 2
            let at = |x: f64, y: f64| (x1 - x0) * (y - y0) - (y1 - y0) * (x - x0);
            let mut side: Poly = [[0.0; N + 1]; N + 1];
            side[0][0] = at(0.0, 0.0) / at(x2, y2);
            side[1][0] = -(y1 - y0) / at(x2, y2);
            side[0][1] = (x1 - x0) / at(x2, y2);
            root = times(&root, &side);
        }
        let height = times(&root, &root);
        // Bernstein's coefficients of `u^a` over degree N are `C(i, a) / C(N, a)`.
        let choose = |n: usize, k: usize| {
            (0..k).fold(1.0, |c, t| c * (n as f64 - t as f64) / (t as f64 + 1.0))
        };
        let net: Vec<Vec<CPoint>> = (0..=N)
            .map(|i| {
                (0..=N)
                    .map(|j| {
                        let mut z = 0.0;
                        for (a, row) in height.iter().enumerate() {
                            for (b, c) in row.iter().enumerate() {
                                z += c * choose(i, a) / choose(N, a) * choose(j, b) / choose(N, b);
                            }
                        }
                        let (x, y) = (20.0 * i as f64 / N as f64, 20.0 * j as f64 / N as f64);
                        CPoint::new(x, y, 27.0 * z, NOW)
                    })
                    .collect()
            })
            .collect();
        let knots: Vec<f64> = [0.0, 1.0].into_iter().flat_map(|t| [t; N + 1]).collect();
        let nurb = NurbSurface::new(net, N, N, knots.clone(), knots).unwrap();
        let surface = Surface::from(BSplineSurface::from_nurb(nurb, false));
        let mut k = Kernel::default();
        let dom = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let (b, f) = face_from_uv_polygon(&mut k, surface, &dom, &corners);
        let bx = calculate_tight_bounding_box(&k, &b, f).unwrap();
        // The search ends within the zone tolerance.
        let tol = zone_tol3d(&k, b.face(f).unwrap().tolerance);
        assert!(tol <= 1e-4, "the face's tolerance {tol}");
        assert!(
            bx.min().z <= 1e-9 && bx.min().z >= -tol - 1e-6,
            "z min {}",
            bx.min().z
        );
        assert!((bx.max().z - 27.0).abs() <= 1e-6, "z max {}", bx.max().z);
    }

    /// #16356's ridge: `g` rises to 1.2791354208441552 at v = 0.20863 (exact in rationals),
    /// dips and rises to 1.45 near v = 0.89.
    const RIDGE: [f64; 6] = [0.2, 2.8, 0.2, 0.2, 2.2, 1.2];

    /// #16356: a cell set aside as monotone (4.) leaves its rising side to the cell beyond
    /// it, which may have been set aside rising toward the same side. On [`RIDGE`] the face is
    /// the square `[0.05, 0.95]^2` with a notch from its top side down to (0.5, 0.62) that
    /// takes the higher peak out, so its own highest point is the lower one, inside it: its
    /// edges reach only 1.0214. Both cells beside the ridge rise toward it in u and their
    /// greatest is in the notch, so both were set aside and the box ended at the edges'.
    /// Mirrored in v (the notch from the bottom side), the ridge outside the face is searched
    /// from its other end, and its points there, up to 1.45, must not count.
    #[test]
    fn tight_box_finds_a_peak_on_a_ridge_between_two_monotone_cells() {
        let peak = 1.279_135_420_844_155;
        // (the bottom or top side has a vertex on the ridge, so that no edge crosses the crease)
        let notched_top = [
            (0.05, 0.05),
            (0.5, 0.05),
            (0.95, 0.05),
            (0.95, 0.95),
            (0.75, 0.95),
            (0.5, 0.62),
            (0.25, 0.95),
            (0.05, 0.95),
        ];
        let mut mirrored = RIDGE;
        mirrored.reverse();
        let notched_bottom = [
            (0.05, 0.05),
            (0.25, 0.05),
            (0.5, 0.38),
            (0.75, 0.05),
            (0.95, 0.05),
            (0.95, 0.95),
            (0.5, 0.95),
            (0.05, 0.95),
        ];
        for (g, corners) in [(RIDGE, &notched_top), (mirrored, &notched_bottom)] {
            let top = ridge_face_top(g, corners);
            // (a piece is set aside within EFF_ZERO_SQRT of `best`, as a cell is)
            assert!(
                top >= peak - EFF_ZERO_SQRT,
                "{g:?}: box top {top} below the face's peak {peak}"
            );
            assert!(
                top <= peak + EFF_ZERO_SQRT,
                "{g:?}: box top {top} above the face's peak {peak}"
            );
        }
    }

    /// #16356: the face of [`RIDGE`] cut to `v >= 0.45` below the notch holds the ridge only
    /// from v = 0.45 (0.979) down through its dip and up to the notch's tip at v = 0.62
    /// (1.0212): its highest point is on the notch's side, 1.0213745651426607 (exact in
    /// rationals) at a quarter of the way up it, which its fitted edge takes to 1.02137397.
    /// The ridge rises on in the notch to 1.45, outside the face: searched, it adds nothing,
    /// and the box is the edges' as before.
    #[test]
    fn a_ridge_that_rises_on_outside_the_face_adds_nothing() {
        let corners = [
            (0.05, 0.45),
            (0.5, 0.45),
            (0.95, 0.45),
            (0.95, 0.95),
            (0.75, 0.95),
            (0.5, 0.62),
            (0.25, 0.95),
            (0.05, 0.95),
        ];
        let top = ridge_face_top(RIDGE, &corners);
        let side = 1.021_374_565_142_660_7;
        // (its fitted edge holds the side to within 1e-6; the trims' boxes clear the ridge in
        // the notch, so no piece of it counts)
        assert!(
            top >= side - 1e-6,
            "box top {top} below the notch's side {side}"
        );
        assert!(
            top <= side + EFF_ZERO_SQRT,
            "box top {top} above the notch's side {side}"
        );
    }

    /// #16356: four cells set aside round a corner, each rising toward the next one's side
    /// across it (left to right below, then up, then right to left above, then down), pass
    /// their highest points on round the corner and back: only the corner holds them. The
    /// crowned face peaks at 4 there, at the middle of its square; the four cells are its
    /// quarters, and the corner counts. Rising away from the sides instead (each toward the
    /// outside), the cells hold their own points and nothing is searched.
    #[test]
    fn cells_that_pass_their_sides_round_a_corner_hold_it() {
        let (k, b, f) = crowned_trimmed_face(0.0);
        let surface = b.face(f).unwrap().surface.clone().unwrap();
        let mut lb: LazyBrep<'_> = (&b).into();
        let up = Vec3::new(0.0, 0.0, 1.0);
        let limits = SearchLimits {
            max_depth: FACE_EXTREME_MAX_DEPTH,
            max_cells: FACE_EXTREME_MAX_CELLS,
        };
        let quarter = |u0: f64, v0: f64| Extent2d::from_bounds(u0, v0, u0 + 10.0, v0 + 10.0);
        let rise = |along_v: bool, up: bool| vec![Rise { along_v, up }];
        let set_aside = |cells: Vec<(Extent2d, Vec<Rise>)>| SetAside {
            cells,
            trims: None,
            knots_u: &[],
            knots_v: &[],
            wrap_u: None,
            wrap_v: None,
        };
        let round = set_aside(vec![
            (quarter(-10.0, -10.0), rise(false, true)),
            (quarter(0.0, -10.0), rise(true, true)),
            (quarter(0.0, 0.0), rise(false, false)),
            (quarter(-10.0, 0.0), rise(true, false)),
        ]);
        let top =
            hold_set_aside_sides(&k, &mut lb, f, &surface, 1e-6, up, 0.0, limits, &round).unwrap();
        assert!((top - 4.0).abs() <= 1e-9, "z max {top}");
        let outward = set_aside(vec![
            (quarter(-10.0, -10.0), rise(false, false)),
            (quarter(0.0, -10.0), rise(false, true)),
            (quarter(0.0, 0.0), rise(true, true)),
            (quarter(-10.0, 0.0), rise(true, true)),
        ]);
        let top = hold_set_aside_sides(&k, &mut lb, f, &surface, 1e-6, up, 0.0, limits, &outward)
            .unwrap();
        assert_eq!(top, 0.0);
    }

    /// A rational single-span patch (degree 2 in u, 1 in v) of the quarter cylinder of
    /// radius 1 about the z axis (z = v): control points `(1, 0)`, `(mid_x, mid_y)`, `(0, 1)`
    /// along u with weights `[1, sqrt(2)/2, 1]` (homogeneous `(w x, w y, w z, w)`).
    fn quarter_cylinder_patch(mid_x: f64, mid_y: f64) -> Surface {
        let w = [1.0, std::f64::consts::FRAC_1_SQRT_2, 1.0];
        let xy = [(1.0, 0.0), (mid_x, mid_y), (0.0, 1.0)];
        let net: Vec<Vec<CPoint>> = (0..3)
            .map(|i| {
                let (x, y) = xy[i];
                [0.0, 1.0]
                    .iter()
                    .map(|&z| CPoint::new(x * w[i], y * w[i], z * w[i], w[i]))
                    .collect()
            })
            .collect();
        let u = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        let v = vec![0.0, 0.0, 1.0, 1.0];
        let nurb = NurbSurface::new(net, 2, 1, u, v).unwrap();
        Surface::from(BSplineSurface::from_nurb(nurb, false))
    }

    /// The cylinder's rational patch is monotone along its axis (`S . z = v` rises over
    /// the whole cell), so [`cell_rises`] settles a cell there.
    #[test]
    fn rational_cylinder_patch_is_monotone_along_its_axis() {
        let k = Kernel::default();
        let patch = quarter_cylinder_patch(1.0, 1.0);
        let cell = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        assert!(
            !cell_rises(&k, &patch, &cell, Vec3::new(0.0, 0.0, 1.0), None)
                .unwrap()
                .is_empty()
        );
    }

    /// With the middle control point raised to `(2, 2)`, `S . x` rises then falls along u
    /// (control values 1, 2, 0): no cell of it is settled by [`cell_rises`].
    #[test]
    fn rational_patch_with_raised_middle_is_not_monotone_along_x() {
        let k = Kernel::default();
        let patch = quarter_cylinder_patch(2.0, 2.0);
        let cell = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        assert!(
            cell_rises(&k, &patch, &cell, Vec3::new(1.0, 0.0, 0.0), None)
                .unwrap()
                .is_empty()
        );
    }

    /// #43949: a patch rises from a side where it is level (its first two rows of control
    /// values the same, to within their rounding), not toward one, where a neighbour's points
    /// across the side may be as high: the quarter cylinder's `x` (control values 1, 1, 0) and
    /// `y` (0, 1, 1), each way along `u`.
    #[test]
    fn a_patch_rises_from_a_side_it_is_level_at_not_toward_one() {
        let k = Kernel::default();
        let cell = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let along_u = |up: bool| vec![Rise { along_v: false, up }];
        let rounding = {
            let patch = quarter_cylinder_patch(1.0, 1.0);
            let SurfaceKind::BSpline(bs) = patch.kind() else {
                panic!("a B-spline");
            };
            sub_patch_rounding(bs)
        };
        let noise = rounding.unwrap();
        let ways = |mid_x: f64, dir: Vec3, rounding: Option<f64>| {
            let patch = quarter_cylinder_patch(mid_x, 1.0);
            cell_rises(&k, &patch, &cell, dir, rounding).unwrap()
        };
        assert_eq!(ways(1.0, -Vec3::X, rounding), along_u(true));
        assert_eq!(ways(1.0, -Vec3::Y, rounding), along_u(false));
        assert_eq!(ways(1.0, Vec3::X, rounding), vec![]);
        assert_eq!(ways(1.0, Vec3::Y, rounding), vec![]);
        // level to within the rounding, and not
        assert_eq!(ways(1.0 + noise, -Vec3::X, rounding), along_u(true));
        assert_eq!(ways(1.0 + 1e3 * noise, -Vec3::X, rounding), vec![]);
        // no rise beyond the rounding: round a closed way every cell could show one
        assert_eq!(ways(1.0, -Vec3::X * noise, rounding), vec![]);
        assert_eq!(ways(1.0, -Vec3::X * (1e3 * noise), rounding), along_u(true));
        // a rounding that is not told, or too great for the search's own margin
        assert_eq!(ways(1.0, -Vec3::X, None), vec![]);
        assert_eq!(ways(1.0, -Vec3::X, Some(EFF_ZERO_SQRT)), vec![]);
    }

    /// #43949: a patch whose control points dip by 1 before they rise by 2 rises no way, however
    /// small or large its weights are: at 1e-200 their products are 0 and at 1e200 infinite, and
    /// the dip would pass for level.
    #[test]
    fn a_patch_whose_weights_cannot_be_multiplied_is_not_seen_to_rise() {
        let k = Kernel::default();
        let cell = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        for scale in [1.0, 1e-200, 1e200] {
            let net: Vec<Vec<CPoint>> = [(0.0, 1.0), (1.0, 0.0), (2.0, 2.0)]
                .iter()
                .map(|&(x, z)| {
                    [(0.0, 1.0), (1.0, 2.0), (2.0, 1.0)]
                        .iter()
                        .map(|&(y, weight)| {
                            let w = weight * scale;
                            CPoint::new(x * w, y * w, z * w, w)
                        })
                        .collect()
                })
                .collect();
            let knots = vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
            let nurb = NurbSurface::new(net, 2, 2, knots.clone(), knots).unwrap();
            let patch = Surface::from(BSplineSurface::from_nurb(nurb, false));
            for dir in [Vec3::Z, -Vec3::Z] {
                let ways = cell_rises(&k, &patch, &cell, dir, Some(1e-15)).unwrap();
                assert_eq!(ways, vec![], "weights of {scale:e}, {dir:?}");
            }
        }
    }

    /// #43949: a sliver of a ring beside its highest circle is boxed downward to its own
    /// points in a few cells. The ring falls away from that circle all the way round, and no
    /// cell on it was seen to rise: the search divided them to its cell limit, 4,096 of them.
    #[test]
    fn a_sliver_at_a_rings_highest_circle_is_boxed_in_a_few_cells() {
        use crate::geom::axis2_placement::Axis2Placement;
        use crate::surface::torus::{Torus, TorusOptions};
        let (major, minor) = (88.0, 1.7);
        // the ring from its highest circle inward, and from its outer circle up to the highest
        let read = [(90.0, 180.0), (0.0, 90.0)].map(|(from, to)| {
            let mut k = Kernel::default();
            let angles = Extent2d::from_bounds(0.0, from, 360.0, to);
            let ring = Surface::from(
                Torus::create_canonical(
                    &k,
                    &Axis2Placement::IDENTITY,
                    major,
                    minor,
                    TorusOptions::default(),
                    Some(&angles),
                )
                .unwrap(),
            );
            let dom = ring.natural_uv_domain_with_nurb(&k).unwrap();
            let at = |u: f64, v: f64| {
                let p = dom.evaluate(u, v);
                (p.x, p.y)
            };
            let corners = if from > 0.0 {
                [at(0.6, 0.0), at(0.602, 0.0), at(0.601, 1e-4)]
            } else {
                [at(0.601, 1.0 - 1e-4), at(0.602, 1.0), at(0.6, 1.0)]
            };
            let (b, f) = face_from_uv_polygon(&mut k, ring, &dom, &corners);
            let before = k.work_counters.face_extreme_control_points();
            let bx = calculate_tight_bounding_box(&k, &b, f).unwrap();
            let (lo, hi) = (bx.min().z, bx.max().z);
            assert!(
                lo > minor - 1e-6 && hi < minor + 1e-6,
                "{from}: z {lo} to {hi}"
            );
            k.work_counters.face_extreme_control_points() - before
        });
        // (each solve reads the ring's 27 control points)
        let most = 27 * 256;
        assert!(read.iter().all(|&read| read <= most), "{read:?} read");
    }

    /// The face of the offset by `0.5` of [`quarter_cylinder_patch`] (an offset surface: a
    /// cylinder of radius 1.5 about the z axis over angles 0 to 90 degrees and z 0 to 1)
    /// trimmed to angles 20 to 70 degrees and z 0.25 to 0.75: two lines along the axis and
    /// two arcs of radius 1.5.
    fn offset_cylinder_face() -> (Kernel, Brep, FaceId) {
        use crate::curve::arc::ArcDefinition;
        use crate::curve::ellipse::Ellipse;
        use crate::surface::offset_surface::OffsetSurface;
        let mut k = Kernel::default();
        let r = 1.5;
        let (a0, a1) = (20.0_f64.to_radians(), 70.0_f64.to_radians());
        let (z0, z1) = (0.25, 0.75);
        let at = |a: f64, z: f64| Point3::new(r * det::cos(a), r * det::sin(a), z);
        let interval = Extent1d::from_min_max(0.0, 1.0);
        let line = |p: Point3, q: Point3| {
            Curve::from(Line::create_line_segment(3, p, q, Some(&interval)).unwrap())
        };
        // (an arc from angle `from` to `to` at height `z`, turning about -z when it runs back)
        let arc = |k: &Kernel, z: f64, from: f64, to: f64| {
            let def = ArcDefinition {
                centre: Point3::new(0.0, 0.0, z),
                axis: Vec3::new(0.0, 0.0, if to > from { 1.0 } else { -1.0 }),
                reference: Vec3::new(det::cos(from), det::sin(from), 0.0),
                radius: r,
                start: 0.0,
                end: (to - from).abs(),
            };
            Curve::from(Ellipse::arc(k, &def).unwrap())
        };
        let curves = vec![
            arc(&k, z0, a0, a1),
            line(at(a1, z0), at(a1, z1)),
            arc(&k, z1, a1, a0),
            line(at(a0, z1), at(a0, z0)),
        ];
        let base = quarter_cylinder_patch(1.0, 1.0);
        let surface = Surface::from(OffsetSurface::new(&k, 0.5, base, true, 0).unwrap());
        let b = trim_surface_with_3d_curves(&mut k, surface, &[4], curves).unwrap();
        let faces = crate::topology::brep::p1::faces(&b, None).unwrap();
        assert_eq!(faces.len(), 1);
        (k, b, faces[0])
    }

    /// #21660: an offset face's tight box is its own, in closed form: `x = 1.5 cos a` falls
    /// and `y = 1.5 sin a` rises with the angle `a` over the face's 20 to 70 degrees, so x
    /// spans `[1.5 cos 70, 1.5 cos 20]`, y `[1.5 sin 20, 1.5 sin 70]` and z the trim's
    /// `[0.25, 0.75]`. Its surface runs on past the trim to x and y 1.5, which is not the
    /// face's: an offset surface has no subpatch whose control points bound a cell.
    #[test]
    fn an_offset_faces_tight_box_is_its_trims_not_its_surfaces() {
        let (k, b, f) = offset_cylinder_face();
        let bx = calculate_tight_bounding_box(&k, &b, f).unwrap();
        let (a0, a1) = (20.0_f64.to_radians(), 70.0_f64.to_radians());
        let want_min = Point3::new(1.5 * det::cos(a1), 1.5 * det::sin(a0), 0.25);
        let want_max = Point3::new(1.5 * det::cos(a0), 1.5 * det::sin(a1), 0.75);
        let (lo, hi) = (bx.min(), bx.max());
        for (got, want) in [
            (lo.x, want_min.x),
            (lo.y, want_min.y),
            (lo.z, want_min.z),
            (hi.x, want_max.x),
            (hi.y, want_max.y),
            (hi.z, want_max.z),
        ] {
            assert!(
                (got - want).abs() <= 1e-9,
                "box {lo:?} {hi:?}, want {want_min:?} {want_max:?}"
            );
        }
    }

    /// #21660: a cell at the search's limits counts with its own bound, not with the
    /// solver's value. Along `(x + y) / sqrt 2` the offset face rises to its radius 1.5 at
    /// 45 degrees; a solve that finds only 1.2 there (a value the surface takes, which bounds
    /// nothing) and limits of no division leave the first cell, the box of the face's trims,
    /// at the limits, which then counts with the enclosure of its definition over that box:
    /// that bound exactly, and at least the face's 1.5.
    #[test]
    fn a_cell_at_the_limits_counts_with_its_bound_not_the_solvers_value() {
        let (k, b, f) = offset_cylinder_face();
        let face = b.face(f).unwrap();
        let surface = face.surface.clone().unwrap();
        let domain = face.uv_domain;
        let mut lb: LazyBrep<'_> = (&b).into();
        let mut short = |_: &mut LazyBrep<'_>, _: &Surface, _: &Extent2d, _: Vec3| {
            Ok(CellDirectedMax {
                top: 1.2,
                in_face: false,
                found: true,
                face_top: -crate::math::BIG_DOUBLE,
                outside: false,
            })
        };
        let dir = Vec3::new(1.0, 1.0, 0.0) * std::f64::consts::FRAC_1_SQRT_2;
        let got = face_directed_max_with(
            &k,
            &mut lb,
            f,
            &surface,
            &domain,
            1e-6,
            dir,
            0.0,
            SearchLimits {
                max_depth: 0,
                max_cells: 0,
            },
            &mut short,
        )
        .unwrap();
        let trims = crate::query::contact::trim_boxes(&k, &b, f)
            .unwrap()
            .unwrap();
        let probe = Point2::new(
            0.5 * (domain.min().x + domain.max().x),
            0.5 * (domain.min().y + domain.max().y),
        );
        let net = NetSurface::of_exact(&k, &surface, &[probe])
            .unwrap()
            .unwrap();
        let bound = net_cell(&net, &trims_domain(&trims, &domain), dir)
            .unwrap()
            .unwrap()
            .top;
        assert!(got == bound && got >= 1.5, "got {got}, bound {bound}");
    }

    /// #21660: the enclosure of the offset cylinder's definition holds the surface over a
    /// cell, and its first partials decide monotony. Over an eighth of the face's trim box in
    /// u, x (`1.5 cos a`) falls with the angle and z (`v`) rises: both monotone, z bounded
    /// from its greatest 0.75 by at most the offset's distance 0.5 (the enclosure of the
    /// normal is not the normal: it is first order in the cell). Over the whole box `(x + y) / sqrt 2` peaks at 45
    /// degrees, inside it: not monotone, and bounded by at least 1.5.
    #[test]
    fn the_offsets_enclosure_bounds_a_cell_and_decides_its_monotony() {
        let (k, b, f) = offset_cylinder_face();
        let face = b.face(f).unwrap();
        let surface = face.surface.clone().unwrap();
        let domain = face.uv_domain;
        let trims = crate::query::contact::trim_boxes(&k, &b, f)
            .unwrap()
            .unwrap();
        let whole = trims_domain(&trims, &domain);
        let (u0, u1) = (whole.min().x, whole.max().x);
        let (um, du) = (0.5 * (u0 + u1), (u1 - u0) / 16.0);
        let cell = Extent2d::from_bounds(um - du, 0.25, um + du, 0.75);
        let probe = Point2::new(
            0.5 * (domain.min().x + domain.max().x),
            0.5 * (domain.min().y + domain.max().y),
        );
        let net = NetSurface::of_exact(&k, &surface, &[probe])
            .unwrap()
            .unwrap();
        let on = |cell: &Extent2d, dir: Vec3| net_cell(&net, cell, dir).unwrap().unwrap();
        let corner = surface
            .evaluate_point(&k, Point2::new(um - du, 0.25))
            .unwrap();
        let x = on(&cell, Vec3::new(1.0, 0.0, 0.0));
        assert!(x.monotone && x.top >= corner.x, "{x:?} {corner:?}");
        let z = on(&cell, Vec3::new(0.0, 0.0, 1.0));
        assert!(z.monotone && z.top >= 0.75 && z.top <= 1.25, "{z:?}");
        let diagonal = on(
            &whole,
            Vec3::new(1.0, 1.0, 0.0) * std::f64::consts::FRAC_1_SQRT_2,
        );
        assert!(!diagonal.monotone && diagonal.top >= 1.5, "{diagonal:?}");
    }

    /// #21660: a cell no trim curve's box meets is wholly outside the face when its middle
    /// is; one inside the face, or one a trim crosses, is not.
    #[test]
    fn a_cell_the_trims_do_not_meet_is_outside_when_its_middle_is() {
        let (k, b, f) = offset_cylinder_face();
        let trims = crate::query::contact::trim_boxes(&k, &b, f)
            .unwrap()
            .unwrap();
        let u_lo = trims.iter().map(|t| t[0]).fold(f64::INFINITY, f64::min);
        let u_hi = trims.iter().map(|t| t[1]).fold(f64::NEG_INFINITY, f64::max);
        let domain = b.face(f).unwrap().uv_domain;
        let mut lb: LazyBrep<'_> = (&b).into();
        let mut outside =
            |cell: Extent2d| cell_outside_face(&k, &mut lb, f, &trims, &cell, 1e-6).unwrap();
        // below the trims in u (angles under 20 degrees), the whole height
        let (d0, d1) = (domain.min(), domain.max());
        assert!(u_lo > d0.x);
        assert!(outside(Extent2d::from_bounds(
            d0.x,
            d0.y,
            0.5 * (d0.x + u_lo),
            d1.y
        )));
        // the middle of the face, clear of its trims
        let (um, vm) = (0.5 * (u_lo + u_hi), 0.5);
        let h = 0.01 * (u_hi - u_lo);
        assert!(!outside(Extent2d::from_bounds(
            um - h,
            vm - 0.01,
            um + h,
            vm + 0.01
        )));
        // the whole domain, which the trims cross
        assert!(!outside(domain));
    }

    /// An analytic face (the quarter-cylinder side of a partial cylinder of radius 5 and
    /// height 10, a cone-kind surface whose base is a B-spline) boxes at `[0,5] x [0,5] x
    /// [0,10]`.
    #[test]
    fn tight_box_of_an_analytic_cylinder_face_is_the_same_with_the_search() {
        let mut k = Kernel::default();
        let brep = crate::primitive::api_primitives::create_partial_cylinder(
            &mut k,
            Point3::new(0.0, 0.0, 0.0),
            5.0,
            10.0,
            0.0,
            90.0,
        )
        .unwrap();
        let faces = crate::topology::brep::p1::faces(&brep, None).unwrap();
        let side = faces
            .into_iter()
            .find(|&f| {
                matches!(
                    brep.face(f).unwrap().surface.as_ref().map(Surface::kind),
                    Some(SurfaceKind::Cone(_))
                )
            })
            .unwrap();
        // Its height is linear in v, so the whole face is monotone along z through the
        // B-spline base of the cone-kind surface (rule 4 of the search).
        let face = brep.face(side).unwrap();
        let surface = face.surface.as_ref().unwrap();
        assert!(
            !cell_rises(&k, surface, &face.uv_domain, Vec3::new(0.0, 0.0, 1.0), None)
                .unwrap()
                .is_empty()
        );
        let bx = calculate_tight_bounding_box(&k, &brep, side).unwrap();
        let (lo, hi) = (bx.min(), bx.max());
        for (got, want) in [
            (lo.x, 0.0),
            (lo.y, 0.0),
            (lo.z, 0.0),
            (hi.x, 5.0),
            (hi.y, 5.0),
            (hi.z, 10.0),
        ] {
            assert!((got - want).abs() <= 1e-6, "{got} vs {want}");
        }
    }

    /// #16249: a cell left unsolved at the search's limits counts with its subpatch's
    /// control-point hull (plus its rounding), raised into the bound so far, not with the
    /// solve's `-BIG_DOUBLE`, which threw away the box of the edges (z 0) and every cell
    /// before it. Every cell here is unsolved (a solve that fails, whose error is
    /// ignored) and the crown is no cell's monotone, so the cell holding the peak reaches
    /// the cell limit, the depth limit, or both. The face rises to 4 at its middle; its
    /// whole net's hull is 9.
    #[test]
    fn unsolved_cell_at_the_search_limits_keeps_a_bound_on_the_face() {
        let (k, b, f) = crowned_trimmed_face(0.0);
        let face = b.face(f).unwrap();
        let surface = face.surface.clone().unwrap();
        let domain = face.uv_domain;
        let mut lb: LazyBrep<'_> = (&b).into();
        let mut unsolved = |_: &mut LazyBrep<'_>, _: &Surface, _: &Extent2d, _: Vec3| {
            Ok(CellDirectedMax {
                top: -crate::math::BIG_DOUBLE,
                in_face: false,
                found: false,
                face_top: -crate::math::BIG_DOUBLE,
                outside: false,
            })
        };
        let up = Vec3::new(0.0, 0.0, 1.0);
        for (max_depth, max_cells) in [(16, 0), (0, 4096), (2, 4096), (2, 3)] {
            let limits = SearchLimits {
                max_depth,
                max_cells,
            };
            let top = face_directed_max_with(
                &k,
                &mut lb,
                f,
                &surface,
                &domain,
                1e-6,
                up,
                0.0,
                limits,
                &mut unsolved,
            )
            .unwrap();
            assert!(
                (4.0..=9.0 + 1e-9).contains(&top),
                "depth {max_depth}, cells {max_cells}: z max {top}"
            );
        }
    }

    /// #13753: a solve's value is no bound on its cell. Every solve here finds a point at
    /// z = 0 on the face's boundary (the edges' value, not inside the face), as the solve
    /// over the Mixed chamfer face did: a cell is set aside only on its control points, so
    /// the cell holding the crown's peak (4) is divided to the search's limits and counts
    /// there with its hull (at most the whole net's, 9), not with the solve's 0, which set
    /// every cell aside at once.
    #[test]
    fn a_solve_that_misses_the_peak_does_not_set_its_cell_aside() {
        let (k, b, f) = crowned_trimmed_face(0.0);
        let face = b.face(f).unwrap();
        let surface = face.surface.clone().unwrap();
        let domain = face.uv_domain;
        let mut lb: LazyBrep<'_> = (&b).into();
        let mut missed = |_: &mut LazyBrep<'_>, _: &Surface, _: &Extent2d, _: Vec3| {
            Ok(CellDirectedMax {
                top: 0.0,
                in_face: false,
                found: true,
                face_top: -crate::math::BIG_DOUBLE,
                outside: false,
            })
        };
        let up = Vec3::new(0.0, 0.0, 1.0);
        for (max_depth, max_cells) in [(16, 4096), (2, 4096), (16, 3)] {
            let limits = SearchLimits {
                max_depth,
                max_cells,
            };
            let top = face_directed_max_with(
                &k,
                &mut lb,
                f,
                &surface,
                &domain,
                1e-6,
                up,
                0.0,
                limits,
                &mut missed,
            )
            .unwrap();
            assert!(
                (4.0..=9.0 + 1e-9).contains(&top),
                "depth {max_depth}, cells {max_cells}: z max {top}"
            );
        }
    }

    /// #13753: the search asks for cancellation at every cell, as a face's search can now
    /// divide to its cell limit. The token is cancelled by the third solve, inside the
    /// search of one direction: the search stops there with the cancellation.
    #[test]
    fn a_cancelled_search_stops_at_its_next_cell() {
        let (mut k, b, f) = crowned_trimmed_face(0.0);
        let token = crate::kernel::CancelToken::new();
        k.set_cancel_token(token.clone());
        let face = b.face(f).unwrap();
        let surface = face.surface.clone().unwrap();
        let domain = face.uv_domain;
        let mut lb: LazyBrep<'_> = (&b).into();
        let mut solves = 0;
        let mut cancelling = |_: &mut LazyBrep<'_>, _: &Surface, _: &Extent2d, _: Vec3| {
            solves += 1;
            if solves == 3 {
                token.cancel();
            }
            Ok(CellDirectedMax {
                top: 0.0,
                in_face: false,
                found: true,
                face_top: -crate::math::BIG_DOUBLE,
                outside: false,
            })
        };
        let limits = SearchLimits {
            max_depth: FACE_EXTREME_MAX_DEPTH,
            max_cells: FACE_EXTREME_MAX_CELLS,
        };
        let got = face_directed_max_with(
            &k,
            &mut lb,
            f,
            &surface,
            &domain,
            1e-6,
            Vec3::new(0.0, 0.0, 1.0),
            0.0,
            limits,
            &mut cancelling,
        );
        assert!(matches!(got, Err(SolidError::Cancelled { .. })), "{got:?}");
    }

    /// A tube closed in v, built as a loft's side face is: u runs along four sections (a
    /// cubic whose control magnitudes are `1, 1.1, 1.05, 0.9` over `[0, 1]`), v around the
    /// closed loop of an ellipse of semi-axes 1 and 0.6 (nine control points, degree 2,
    /// weights `1` and `1/sqrt 2`, knots `0,0,0,1,1,2,2,3,3,4,4,4`; `v = 0` and `v = 4`
    /// meet). Its greatest x is 1.052 at `u = 0.354`, a ridge inside the face at `v` near
    /// 1, past the face's ends at 1: no edge of it holds that value.
    fn closed_tube_with_a_bulge() -> Surface {
        let scale = [1.0, 1.1, 1.05, 0.9];
        let w = 1.0 / 2.0_f64.sqrt();
        let loop_xy = [
            (0.0, 0.6),
            (1.0, 0.6),
            (1.0, 0.0),
            (1.0, -0.6),
            (0.0, -0.6),
            (-1.0, -0.6),
            (-1.0, 0.0),
            (-1.0, 0.6),
            (0.0, 0.6),
        ];
        let weights = [1.0, w, 1.0, w, 1.0, w, 1.0, w, 1.0];
        let net: Vec<Vec<CPoint>> = (0..4)
            .map(|i| {
                loop_xy
                    .iter()
                    .zip(weights)
                    .map(|(&(x, y), weight)| {
                        CPoint::weighted(
                            Vec3::new(scale[i] * x, scale[i] * y, 10.0 * i as f64),
                            weight,
                        )
                    })
                    .collect()
            })
            .collect();
        let u = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
        let v = vec![0.0, 0.0, 0.0, 1.0, 1.0, 2.0, 2.0, 3.0, 3.0, 4.0, 4.0, 4.0];
        let nurb = NurbSurface::new(net, 3, 2, u, v).unwrap();
        Surface::from(BSplineSurface::from_nurb(nurb, false))
    }

    /// The kernel, B-rep and face over [`closed_tube_with_a_bulge`]'s whole domain
    /// (`[0, 1]` by `[0, 4]`), with no edges: the box it starts from is none at all.
    fn closed_tube_face() -> (Kernel, Brep, FaceId) {
        let mut b = Brep::new();
        let s = b.add_shell().unwrap();
        let domain = Extent2d::from_bounds(0.0, 0.0, 1.0, 4.0);
        let f = b
            .add_face_record(Face {
                surface: Some(closed_tube_with_a_bulge()),
                faceuse: None,
                uv_domain: domain,
                tolerance: 1e-6,
                ..Face::new(s)
            })
            .unwrap();
        (Kernel::default(), b, f)
    }

    /// #23004: a face closed in a way is decided on its cells' control points, as one open
    /// both ways is. The whole-domain solve of the loft's side face found 38, its greatest
    /// edge, and missed the ridge at 40.1244: the fork set the cell aside on that value and
    /// boxed the face to 38. Here the solve reports the value 1 the ends hold and misses the
    /// ridge; the cells' hulls bound the face, and the box holds every point of it.
    #[test]
    fn a_closed_faces_ridge_is_boxed_although_the_solve_misses_it() {
        let (k, b, f) = closed_tube_face();
        let face = b.face(f).unwrap();
        let surface = face.surface.clone().unwrap();
        let domain = face.uv_domain;
        let mut sampled = 0.0_f64;
        for i in 0..=100 {
            let u = domain.min().x + 0.01 * (domain.max().x - domain.min().x) * f64::from(i);
            for j in 0..=100 {
                let v = domain.min().y + 0.01 * (domain.max().y - domain.min().y) * f64::from(j);
                let mut eval = SurfaceEval::with_uv(&k, Some(&surface), u, v);
                let p = eval_pos(&mut eval).unwrap();
                sampled = sampled.max(p.x);
            }
        }
        let mut lb: LazyBrep<'_> = (&b).into();
        let mut missed = |_: &mut LazyBrep<'_>, _: &Surface, _: &Extent2d, _: Vec3| {
            Ok(CellDirectedMax {
                top: 1.0,
                in_face: false,
                found: true,
                face_top: -crate::math::BIG_DOUBLE,
                outside: false,
            })
        };
        let top = face_directed_max_with(
            &k,
            &mut lb,
            f,
            &surface,
            &domain,
            1e-6,
            Vec3::new(1.0, 0.0, 0.0),
            1.0,
            SearchLimits {
                max_depth: FACE_EXTREME_MAX_DEPTH,
                max_cells: FACE_EXTREME_MAX_CELLS,
            },
            &mut missed,
        )
        .unwrap();
        assert!(
            top >= sampled,
            "x max {top} is below the face's own {sampled}"
        );
        assert!(top <= 1.1, "x max {top} is above the control points' 1.1");
    }
    /// The rounding of a subpatch's hull is a small finite bound for the crown, and none
    /// when it overflows (a rational net with coordinates near `1e100` and weights `1e-300`
    /// and 1): an unsolved cell then counts with the surface's loose box, not the hull.
    #[test]
    fn sub_patch_rounding_overflow_falls_back_to_the_loose_box() {
        let crown = crowned_height_field(0.0);
        let SurfaceKind::BSpline(bs) = crown.kind() else {
            panic!("the crown is a B-spline");
        };
        let r = sub_patch_rounding(bs).unwrap();
        assert!(r > 0.0 && r < 1e-11, "rounding {r}");

        let w = [[1e-300, 1.0], [1.0, 1.0]];
        let net: Vec<Vec<CPoint>> = (0..2)
            .map(|i| {
                (0..2)
                    .map(|j| {
                        let (x, y) = ([0.0, 1e100][i], [0.0, 1e100][j]);
                        CPoint::new(x * w[i][j], y * w[i][j], 1e100 * w[i][j], w[i][j])
                    })
                    .collect()
            })
            .collect();
        let knots = vec![0.0, 0.0, 1.0, 1.0];
        let nurb = NurbSurface::new(net, 1, 1, knots.clone(), knots).unwrap();
        let wild = Surface::from(BSplineSurface::from_nurb(nurb, false));
        let SurfaceKind::BSpline(wild_bs) = wild.kind() else {
            panic!("a B-spline");
        };
        assert!(sub_patch_rounding(wild_bs).is_none());
        let (k, b, f) = crowned_trimmed_face(0.0);
        let lb: LazyBrep<'_> = (&b).into();
        let cell = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        // the cell then counts with the surface's loose box over it, which holds the
        // patch's highest control value 1e100, not with the hull 1 alone
        let top = unsolved_cell_top(&k, &lb, f, &wild, &cell, Some(1.0), Vec3::Z).unwrap();
        assert!(top >= 1e100, "loose top {top}");
    }

    /// A procedural blend's base is its net, which lies within the definition's certified
    /// bound of the surface its evaluation answers from: a cell bounded by the net's hull
    /// is raised by that bound as well as by the hull's rounding.
    #[test]
    fn a_procedural_blends_hull_is_raised_by_its_nets_bound() {
        use crate::surface::procedural_blend::{BlendDefinitionInput, ProceduralBlend};
        let square = |z: f64| {
            BSplineSurface::create_bilinear_surface(
                Point3::new(0.0, 0.0, z),
                Point3::new(10.0, 0.0, z),
                Point3::new(0.0, 10.0, z),
                Point3::new(10.0, 10.0, z),
            )
            .unwrap()
        };
        let line = || {
            BSplineCurve::create_line_segment(
                3,
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(1.0, 0.0, 0.0),
            )
            .unwrap()
        };
        let (s0, s1) = (Surface::from(square(0.0)), Surface::from(square(1.0)));
        let (leader, seed0, seed1) = (line(), line(), line());
        let bound = 1e-3;
        let input = BlendDefinitionInput {
            supports: [&s0, &s1],
            sides: [1.0, 1.0],
            offsets: [2.0, 2.0],
            law: None,
            order: 1,
            thumbweight: 0.0,
            leader: &leader,
            seeds: [&seed0, &seed1],
            bound,
            chamfer: None,
        };
        let k0 = Kernel::default();
        let pb = ProceduralBlend::create(&k0, &square(0.5), &input, |_, w| w < 1.0).unwrap();
        let rounding = sub_patch_rounding(pb.net()).unwrap();
        let blend = Surface::from(pb);
        let (k, b, f) = crowned_trimmed_face(0.0);
        let lb: LazyBrep<'_> = (&b).into();
        let cell = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let top = unsolved_cell_top(&k, &lb, f, &blend, &cell, Some(0.5), Vec3::Z).unwrap();
        assert!(top >= 0.5 + rounding + bound, "top {top}");

        // The same enclosure decides whether a cell can skip its solve. Its hull
        // alone is below all three starting values, but the certificate and the
        // extraction rounding keep the first two cells eligible for an exact solve.
        for (best, expected_calls) in [
            (0.5 + bound / 2.0, 1),
            (0.5 + bound + rounding / 2.0, 1),
            (0.5 + 2.0 * bound, 0),
        ] {
            let mut lb: LazyBrep<'_> = (&b).into();
            let mut calls = 0;
            let got = face_directed_max_with(
                &k,
                &mut lb,
                f,
                &blend,
                &cell,
                0.0,
                Vec3::Z,
                best,
                SearchLimits {
                    max_depth: 0,
                    max_cells: 0,
                },
                &mut |_, _, _, _| {
                    calls += 1;
                    Ok(CellDirectedMax {
                        top: best,
                        in_face: true,
                        found: true,
                        face_top: best,
                        outside: false,
                    })
                },
            )
            .unwrap();
            assert_eq!(got, best);
            assert_eq!(calls, expected_calls, "starting bound {best}");
        }
    }

    /// The surface's global maximum lies inside the trim (no peak outside): the face's
    /// extreme 4, as upstream's global solve gives it.
    #[test]
    fn tight_box_with_the_peak_inside_the_trim_agrees_with_upstream() {
        let bx = crowned_trimmed_face_box(0.0);
        assert!((bx.max().z - 4.0).abs() <= 1e-9, "z max {}", bx.max().z);
    }

    /// WR-660's swept cap: a cell past its surface's domain (by one ulp, or by more) has
    /// the surface's points over its intersection with that domain, and the subpatch over
    /// that intersection decides it; a cell clear of the domain has no subpatch, and nor
    /// has a cell past the domain of a surface that evaluates out of bounds.
    #[test]
    fn a_cell_past_its_surfaces_domain_is_decided_on_the_part_inside_it() {
        let k = Kernel::default();
        let surface = crowned_height_field(0.0);
        // One ulp below u = -20, and 3 past v = 20; u = -5 is a knot, so no snapping.
        let cell = Extent2d::from_bounds(f64::next_down(-20.0), -20.0, -5.0, 23.0);
        let patch = cell_patch(&k, &surface, &cell)
            .unwrap()
            .expect("a subpatch");
        let d = patch.natural_uv_domain();
        assert_eq!(
            [d.min().x, d.min().y, d.max().x, d.max().y].map(f64::to_bits),
            [-20.0_f64, -20.0, -5.0, 20.0].map(f64::to_bits)
        );
        let clear = Extent2d::from_bounds(21.0, -20.0, 22.0, 20.0);
        assert!(cell_patch(&k, &surface, &clear).unwrap().is_none());
        // Evaluating out of bounds, the surface extrapolates past its domain: the
        // subpatch over the intersection does not hold those points, so it decides nothing.
        let SurfaceKind::BSpline(bs) = surface.kind() else {
            panic!("a B-spline");
        };
        bs.set_out_of_bounds_enabled_in_place(true);
        assert!(cell_patch(&k, &surface, &cell).unwrap().is_none());
        let inside = Extent2d::from_bounds(-20.0, -20.0, -5.0, 20.0);
        assert!(cell_patch(&k, &surface, &inside).unwrap().is_some());
    }

    /// A face made over a UV domain far smaller than the tolerance has no vertex and no
    /// edge. Its box is the control-point hull of the surface's subpatch over that domain:
    /// finite, holding the face's points, and as small as the patch. The search would have
    /// taken the empty box of its edges as its bounds and returned them as points, +-1e20 on
    /// every axis.
    #[test]
    fn tight_box_of_a_face_without_edges_is_its_surfaces_box() {
        edgeless_face_box_holds_its_surface(&crowned_height_field(0.0));
    }

    /// (#17685) An edgeless face whose surface has an infinite or a NaN control point, or
    /// an infinite weight, has no finite bound to name: the box is the typed refusal ("has
    /// no finite bound"), as `edgeless_face_bodies_fail_check_brep_level_2` rules for its
    /// "nan net" case. Main returned Ok with the empty box's inverted bounds (+-1e20) for
    /// the infinite one, and a NaN one passed the loose box's min and max to a box of the
    /// other control points.
    #[test]
    fn edgeless_face_on_a_non_finite_net_is_refused() {
        use crate::topology::brep::p2::ArenaNotifyState;
        use crate::topology::brep::p8::{create_face_from_surface, FaceBuildEnv};
        // An infinite or NaN z, then an infinite weight (the rest of that net weighted 1).
        for (bad, weight) in [
            (f64::INFINITY, false),
            (f64::NAN, false),
            (f64::INFINITY, true),
        ] {
            let knots = vec![0.0, 0.0, 1.0, 1.0];
            let mut net = vec![
                vec![
                    CPoint::new(0.0, 0.0, 0.0, NOW),
                    CPoint::new(0.0, 1.0, 0.0, NOW),
                ],
                vec![
                    CPoint::new(1.0, 0.0, 0.0, NOW),
                    CPoint::new(1.0, 1.0, 0.0, NOW),
                ],
            ];
            let good = NurbSurface::new(net.clone(), 1, 1, knots.clone(), knots.clone()).unwrap();
            if weight {
                for row in &mut net {
                    for c in row.iter_mut() {
                        *c = CPoint::new(c.x, c.y, c.z, 1.0);
                    }
                }
                net[1][1] = CPoint::new(1.0, 1.0, 0.0, bad);
            } else {
                net[1][1] = CPoint::new(1.0, 1.0, bad, NOW);
            }
            let nurb = NurbSurface::new(net, 1, 1, knots.clone(), knots).unwrap();
            let mut k = Kernel::default();
            let mut b = crate::topology::brep::p3::new_brep(
                &mut k,
                crate::geom::tol::USE_DEFAULT,
                crate::geom::tol::USE_DEFAULT,
            )
            .unwrap();
            let domain = Extent2d::from_bounds(0.5, 0.5, 0.500_001, 0.500_001);
            let f = {
                let mut state = ArenaNotifyState::new(&b);
                let mut env = state.env(None);
                let mut marks = crate::topology::topology_traverser::Marks::default();
                let this_face = |f: FaceId| loopuse::notify_ref(EntityRef::Face(f));
                let mut fenv = FaceBuildEnv {
                    env: &mut env,
                    marks: &mut marks,
                    this_face: &this_face,
                };
                let surface = Surface::from(BSplineSurface::from_nurb(good, false));
                create_face_from_surface(&mut k, &mut b, Some(surface), &domain, &mut fenv).unwrap()
            };
            assert!(face_edges(&b, f).unwrap().is_empty(), "no edges");
            // made on the finite patch (a non-finite one is refused when its face is made),
            // then given the non-finite one over the same domain
            b.face_mut(f).unwrap().surface =
                Some(Surface::from(BSplineSurface::from_nurb(nurb, false)));
            let got = calculate_tight_bounding_box(&k, &b, f);
            assert!(
                matches!(&got, Err(SolidError::InvalidInput { reason, .. })
                    if reason.contains("has no finite bound")),
                "{bad} (weight {weight}): {got:?}"
            );
        }
    }

    /// (#17685) `query.brep` gen0128: a biquadratic patch whose u = 0 row of control
    /// points lies on the z axis, so that side of the face is a curve that runs up the
    /// axis, stops and turns back down. The face is highest there, at the peak of that
    /// curve, 0.4367128727741329 (exact rational arithmetic on the net, to 6e-22). The
    /// search counts only points inside the face; the side's extreme comes from its
    /// edge's tight box, which ended at 0.43534 before the curve's tight box took the
    /// points where z stops changing. The box holds the peak to within 4 ulp and no more
    /// than rounding above it.
    #[test]
    fn tight_box_holds_a_face_side_that_turns_back() {
        use crate::topology::brep::p2::ArenaNotifyState;
        use crate::topology::brep::p8::{create_face_from_surface, FaceBuildEnv};
        let rows: [[[f64; 3]; 5]; 3] = [
            [
                [0.0, 0.0, 0.336_409_316_230_782_1],
                [0.0, 0.0, 0.448_428_932_357_200_6],
                [0.0, 0.0, 0.412_240_069_159_368_5],
                [0.0, 0.0, -0.128_554_999_916_893],
                [0.0, 0.0, -0.388_250_346_477_554_63],
            ],
            [
                [1.0, 0.0, -0.464_284_290_957_214],
                [1.0, 1.0, 0.263_688_656_688_936_7],
                [1.0, 2.0, 0.294_186_553_657_282_3],
                [1.0, 3.0, -0.419_737_902_943_591_15],
                [1.0, 4.0, 0.065_511_759_192_359_3],
            ],
            [
                [2.0, 0.0, 0.056_174_992_418_487_78],
                [2.0, 1.0, -0.497_924_535_172_539_54],
                [2.0, 2.0, 0.161_691_281_757_247_23],
                [2.0, 3.0, 0.341_229_374_113_694_9],
                [2.0, 4.0, -0.463_918_657_057_931],
            ],
        ];
        let net: Vec<Vec<CPoint>> = rows
            .iter()
            .map(|row| {
                row.iter()
                    .map(|p| CPoint::new(p[0], p[1], p[2], NOW))
                    .collect()
            })
            .collect();
        let knots_v = vec![
            0.0,
            0.0,
            0.0,
            0.324_471_410_413_183_8,
            0.897_412_383_425_158_5,
            1.0,
            1.0,
            1.0,
        ];
        let nurb =
            NurbSurface::new(net, 2, 2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0], knots_v).unwrap();
        let surface = Surface::from(BSplineSurface::from_nurb(nurb, false));
        let mut k = Kernel::default();
        let mut b = crate::topology::brep::p3::new_brep(
            &mut k,
            crate::geom::tol::USE_DEFAULT,
            crate::geom::tol::USE_DEFAULT,
        )
        .unwrap();
        let domain = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let f = {
            let mut state = ArenaNotifyState::new(&b);
            let mut env = state.env(None);
            let mut marks = crate::topology::topology_traverser::Marks::default();
            let this_face = |f: FaceId| loopuse::notify_ref(EntityRef::Face(f));
            let mut fenv = FaceBuildEnv {
                env: &mut env,
                marks: &mut marks,
                this_face: &this_face,
            };
            create_face_from_surface(&mut k, &mut b, Some(surface), &domain, &mut fenv).unwrap()
        };
        let top = calculate_tight_bounding_box(&k, &b, f).unwrap().max().z;
        let (peak_lo, peak_hi) = (0.436_712_872_774_132_9, 0.436_712_872_774_132_95);
        // The side is the curve at a parameter where z changes by at most its rounding
        // from the peak: within 4 ulp of the exact interval, on both sides.
        assert!(
            top >= peak_lo - 4.0 * f64::EPSILON * peak_lo,
            "box top {top} below the peak {peak_lo}"
        );
        assert!(
            top <= peak_hi + 4.0 * f64::EPSILON,
            "box top {top} above the peak"
        );
    }

    /// The same for a plane, which the box's planar early return used to leave empty.
    #[test]
    fn tight_box_of_a_planar_face_without_edges_is_its_planes_box() {
        let plane = Plane::from_normal(Vec3::new(0.0, 0.0, 2.0), Vec3::new(0.0, 0.0, 1.0));
        edgeless_face_box_holds_its_surface(&Surface::from(plane));
    }

    /// A plane evaluates analytically (`O + u su X + v sv Y`), not through its bilinear
    /// base: its edgeless box holds the analytic points over the domain, the four corners
    /// and points between them, and stays within a few roundings of their box (a plane at
    /// z 2, so z is 2 to rounding).
    #[test]
    fn edgeless_plane_box_holds_its_analytic_points() {
        let plane = Plane::new(
            Point3::new(3.0, -7.0, 2.0),
            Vec3::new(0.6, 0.8, 0.0),
            Vec3::new(-0.8, 0.6, 0.0),
            Vec2::new(1.7, 0.3),
            &Extent2d::from_bounds(-50.0, -50.0, 50.0, 50.0),
        );
        let domain = Extent2d::from_bounds(-11.3, 4.1, 23.9, 17.7);
        let bx = plane_evaluation_box(&plane, &domain).expect("finite");
        let (lo, hi) = (bx.min(), bx.max());
        let mut exact_lo = Point3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY);
        let mut exact_hi = -exact_lo;
        for i in 0..=20 {
            for j in 0..=20 {
                let uv = domain.evaluate(f64::from(i) / 20.0, f64::from(j) / 20.0);
                let p = plane.evaluate_point(uv);
                assert!(
                    p.x >= lo.x && p.y >= lo.y && p.z >= lo.z,
                    "{p:?} below {lo:?}"
                );
                assert!(
                    p.x <= hi.x && p.y <= hi.y && p.z <= hi.z,
                    "{p:?} above {hi:?}"
                );
                exact_lo = Point3::new(
                    exact_lo.x.min(p.x),
                    exact_lo.y.min(p.y),
                    exact_lo.z.min(p.z),
                );
                exact_hi = Point3::new(
                    exact_hi.x.max(p.x),
                    exact_hi.y.max(p.y),
                    exact_hi.z.max(p.z),
                );
            }
        }
        for (a, b) in [(lo, exact_lo), (exact_hi, hi)] {
            let gap = b - a;
            assert!(
                gap.x <= 1e-12 && gap.y <= 1e-12 && gap.z <= 1e-14,
                "widened by {gap:?}"
            );
        }
        // past the analytic domain the plane clamps, so the box ends where the clamp does
        let past = plane_evaluation_box(&plane, &Extent2d::from_bounds(40.0, 40.0, 90.0, 90.0));
        let inside = plane_evaluation_box(&plane, &Extent2d::from_bounds(40.0, 40.0, 50.0, 50.0));
        assert_eq!(past, inside);
    }

    /// A face whose edges have no curves gives no edge box, so the search's premise (the
    /// edges hold the face's extremes) fails as for a face without edges: the box is the
    /// surface's over the face's domain, holding the crown's peak and its trim corners.
    #[test]
    fn tight_box_of_a_face_whose_edges_have_no_curves_is_its_surfaces_box() {
        let (k, mut b, f) = crowned_trimmed_face(0.0);
        let edges = face_edges(&b, f).unwrap();
        assert!(!edges.is_empty());
        for e in edges {
            b.edge_mut(e).unwrap().curve = None;
        }
        let bx = calculate_tight_bounding_box(&k, &b, f).unwrap();
        let (lo, hi) = (bx.min(), bx.max());
        let surface = crowned_height_field(0.0);
        let domain = b.face(f).unwrap().uv_domain;
        for (s, t) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0), (0.5, 0.5)] {
            let p = surface.evaluate_point(&k, domain.evaluate(s, t)).unwrap();
            assert!(
                p.x >= lo.x
                    && p.y >= lo.y
                    && p.z >= lo.z
                    && p.x <= hi.x
                    && p.y <= hi.y
                    && p.z <= hi.z,
                "{p:?} outside {lo:?} .. {hi:?}"
            );
        }
        assert!(hi.z >= 4.0, "the crown's peak: z max {}", hi.z);
        assert!(
            lo.x.is_finite() && hi.x.is_finite() && hi.x - lo.x < 1e3,
            "{lo:?} .. {hi:?}"
        );
    }

    fn edgeless_face_box_holds_its_surface(surface: &Surface) {
        use crate::topology::brep::p2::ArenaNotifyState;
        use crate::topology::brep::p8::{create_face_from_surface, FaceBuildEnv};
        let mut k = Kernel::default();
        let mut b = crate::topology::brep::p3::new_brep(
            &mut k,
            crate::geom::tol::USE_DEFAULT,
            crate::geom::tol::USE_DEFAULT,
        )
        .unwrap();
        let domain = Extent2d::from_bounds(0.5, 0.5, 0.500_001, 0.500_001);
        let f = {
            let mut state = ArenaNotifyState::new(&b);
            let mut env = state.env(None);
            let mut marks = crate::topology::topology_traverser::Marks::default();
            let this_face = |f: FaceId| loopuse::notify_ref(EntityRef::Face(f));
            let mut fenv = FaceBuildEnv {
                env: &mut env,
                marks: &mut marks,
                this_face: &this_face,
            };
            create_face_from_surface(&mut k, &mut b, Some(surface.clone()), &domain, &mut fenv)
                .unwrap()
        };
        assert!(face_edges(&b, f).unwrap().is_empty(), "no edges");
        let bx = calculate_tight_bounding_box(&k, &b, f).unwrap();
        let (lo, hi) = (bx.min(), bx.max());
        // the surface's points over the domain (its corners and middle) lie in the box,
        // which is no wider than the patch (1e-6 across in x and y, the crown's slope there
        // is below 1, and the hull's rounding is far below that)
        for (s, t) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0), (0.5, 0.5)] {
            let p = surface.evaluate_point(&k, domain.evaluate(s, t)).unwrap();
            assert!(
                p.x >= lo.x
                    && p.y >= lo.y
                    && p.z >= lo.z
                    && p.x <= hi.x
                    && p.y <= hi.y
                    && p.z <= hi.z,
                "{p:?} outside {lo:?} .. {hi:?}"
            );
        }
        let size = hi - lo;
        assert!(
            size.x < 2e-6 && size.y < 2e-6 && size.z < 2e-6,
            "box {lo:?} .. {hi:?}"
        );
    }

    /// The one valid-to-refusal change of the edgeless branch is a face without edge boxes
    /// whose loose box is not finite. A face made over a domain under the tolerance has no
    /// edge, and its body fails `check_brep` at Level 2 on its topology (`SmBrep` test 126),
    /// finite or with a NaN in its net, its domain or its tolerance. Of those NaN cases only
    /// the NaN net reaches the refusal (its box has no finite bound); the domain and
    /// tolerance cases keep a finite hull or loose box.
    #[test]
    fn edgeless_face_bodies_fail_check_brep_level_2() {
        use crate::topology::brep::p2::ArenaNotifyState;
        use crate::topology::brep::p8::{create_face_from_surface, FaceBuildEnv};
        use crate::topology::brep::validation::{check_brep, BrepCheck, CheckLevel};
        let n = 4;
        let knots = vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0];
        let surface_with = |hole: f64| {
            let net: Vec<Vec<CPoint>> = (0..n)
                .map(|i| {
                    (0..n)
                        .map(|j| {
                            let z = if (i, j) == (1, 2) { hole } else { 0.0 };
                            CPoint::new(
                                f64::from(i as u32) / 3.0,
                                f64::from(j as u32) / 3.0,
                                z,
                                NOW,
                            )
                        })
                        .collect()
                })
                .collect();
            let nurb = NurbSurface::new(net, 3, 3, knots.clone(), knots.clone()).unwrap();
            Surface::from(BSplineSurface::from_nurb(nurb, false))
        };
        // (the face is made on a finite net, which face making requires, and then given the
        // net with the NaN, as a body read from a file can carry it)
        let surface = surface_with(0.25);
        let mut k = Kernel::default();
        let mut b = crate::topology::brep::p3::new_brep(
            &mut k,
            crate::geom::tol::USE_DEFAULT,
            crate::geom::tol::USE_DEFAULT,
        )
        .unwrap();
        let domain = Extent2d::from_bounds(0.5, 0.5, 0.500_001, 0.500_001);
        let f = {
            let mut state = ArenaNotifyState::new(&b);
            let mut env = state.env(None);
            let mut marks = crate::topology::topology_traverser::Marks::default();
            let this_face = |f: FaceId| loopuse::notify_ref(EntityRef::Face(f));
            let mut fenv = FaceBuildEnv {
                env: &mut env,
                marks: &mut marks,
                this_face: &this_face,
            };
            create_face_from_surface(&mut k, &mut b, Some(surface), &domain, &mut fenv).unwrap()
        };
        assert!(face_edges(&b, f).unwrap().is_empty(), "no edges");
        let good = b.clone_standing_for_self().unwrap();
        for variant in ["nan net", "nan domain", "nan tolerance"] {
            let mut b = good.clone_standing_for_self().unwrap();
            match variant {
                "nan net" => b.face_mut(f).unwrap().surface = Some(surface_with(f64::NAN)),
                "nan domain" => {
                    b.face_mut(f).unwrap().uv_domain =
                        Extent2d::from_bounds(0.5, 0.5, f64::NAN, 0.500_001);
                }
                _ => b.face_mut(f).unwrap().tolerance = f64::NAN,
            }
            let r = calculate_tight_bounding_box(&k, &b, f);
            let check = check_brep(&mut k, &mut b, CheckLevel::Level2);
            eprintln!(
                "{variant}: tight box {r:?}; check_brep Level 2 valid {:?} lines {:?}",
                check.as_ref().map(BrepCheck::is_valid),
                check.as_ref().map(BrepCheck::lines)
            );
            // a NaN in the net leaves no finite bound, so the box is the typed refusal; the
            // domain and tolerance cases keep a finite hull or loose box
            if variant == "nan net" {
                assert!(
                    matches!(&r, Err(SolidError::InvalidInput { reason, .. })
                        if reason.contains("has no finite bound")),
                    "{variant}: {r:?}"
                );
            } else {
                assert!(r.is_ok(), "{variant}: {r:?}");
            }
            assert!(!check.unwrap().is_valid(), "{variant} passes Level 2");
        }
        // The edgeless body itself, finite as made, fails Level 2 (its faceuse has no
        // loopuse, `SmBrep` test 126), as on main: the validation is not touched here.
        let mut b = good;
        let check = check_brep(&mut k, &mut b, CheckLevel::Level2).unwrap();
        assert!(!check.is_valid(), "the edgeless body passes Level 2");
    }

    #[test]
    fn sector_classification_into_the_face_is_inside() {
        let k = Kernel::default();
        let mut b = Brep::new();
        let f = square(&mut b, 0.0);
        let curve = Curve::from(Line::from_points(
            Point3::new(0.5, 0.0, 0.0),
            Point3::new(0.5, 0.5, 0.0),
            3,
        ));
        let eu = |orientation| SectorEdgeuse {
            edgeuse: EdgeuseId::from_index(0),
            param: 0.5,
            zone_tol_3d: 1e-6,
            orientation,
        };
        let input = SectorClassifyInput {
            eu1: eu(OrientType::Same),
            eu2: eu(OrientType::Opposite),
            curve: &curve,
            curve_interval: curve.natural_interval(),
            curve_orientation: OrientType::Same,
            curve_zone_tol_3d: 1e-6,
            on_singularity: false,
            singularity_uv: Point2::new(0.0, 0.0),
            uv_space_okay: true,
        };
        // both binormals point into the face along the curve: the "low work" exit
        let r = sector_classify_curve_on(&k, &mut b, f, &input).unwrap();
        assert_eq!(
            r,
            SectorClass {
                inside: true,
                possible_problem: false,
                problem: ClassifyProblem::None,
            }
        );
    }

    // #21178: [`sector_classify_curve_on`]'s loop-containment retry takes the side of a point
    // only once it is more than the intersection tolerance off both of the sector's edges.
    //
    // The face is the unit square on `z = 0` (edges and vertices to 1e-6), and the vertex is its
    // corner (1, 0), between the edge use along the bottom (into the vertex) and the one up the
    // right side (out of it). Each curve is a polyline (degree 1, parametrised by length) that
    // leaves the corner along the bottom edge, 2.5e-5 off it (inside the 4.1e-5 intersection
    // tolerance: 1e-6 for the edge, 4e-5 for the curve, but past the edge's own), over arc length
    // 1e-3 to 2e-2, and then turns square off it, out of the face or into it. Part 1 sees the
    // secants toggle (or runs out of curve), so the retry runs.

    /// The curve's tolerance.
    const CURVE_TOL: f64 = 4e-5;
    /// How far the curve runs off the bottom edge before it turns.
    const OFF: f64 = 2.5e-5;

    /// The polyline through `(x, y)` on `z = 0`, its parameter the arc length.
    fn polyline(points: &[(f64, f64)]) -> Curve {
        let mut knots = vec![0.0, 0.0];
        let mut s = 0.0;
        for w in points.windows(2) {
            s += det::hypot(w[1].0 - w[0].0, w[1].1 - w[0].1);
            knots.push(s);
        }
        knots.push(s);
        let pw = points
            .iter()
            .map(|&(x, y)| CPoint::new(x, y, 0.0, NOW))
            .collect();
        Curve::from(BSplineCurve::from_nurb(
            NurbCurve::new(pw, 1, knots).unwrap(),
            3,
            false,
        ))
    }

    /// A curve from the corner (1, 0) along the bottom edge, `side` × 2.5e-5 off it (+1 into the
    /// face), then square off it to `side_after` × 0.1.
    fn hugging(side: f64, side_after: f64) -> Curve {
        polyline(&[
            (1.0, 0.0),
            (0.999, side * OFF),
            (0.98, side * OFF),
            (0.98, side * OFF + side_after * 0.1),
        ])
    }

    /// The square with its vertices' vertex uses listed (`square` leaves them to the edge uses),
    /// trimmed from the plane over `[-1, 2]^2` (the same parameters), so that a point beside the
    /// square drops to its own UV point, not onto the square's edge.
    fn square_with_vertexuses(b: &mut Brep) -> FaceId {
        let f = square(b, 0.0);
        let wide = Extent2d::from_bounds(-1.0, -1.0, 2.0, 2.0);
        b.face_mut(f).unwrap().surface = Some(Surface::from(Plane::new(
            Point3::new(0.0, 0.0, 0.0),
            Vec3::X,
            Vec3::Y,
            Vec2::new(1.0, 1.0),
            &wide,
        )));
        for i in 0..4 {
            b.vertex_mut(VertexId::from_index(i)).unwrap().vertexuses =
                vec![VertexuseId::from_index(i)];
        }
        f
    }

    /// [`sector_classify_curve_on`] at the corner (1, 0), as `FindVertexSector` asks it.
    fn classify(curve: &Curve) -> SectorClass {
        let k = Kernel::default();
        let mut b = Brep::new();
        let f = square_with_vertexuses(&mut b);
        let input = SectorClassifyInput {
            eu1: SectorEdgeuse {
                edgeuse: EdgeuseId::from_index(1),
                param: 0.0,
                zone_tol_3d: 1e-6,
                orientation: OrientType::Same,
            },
            eu2: SectorEdgeuse {
                edgeuse: EdgeuseId::from_index(0),
                param: 1.0,
                zone_tol_3d: 1e-6,
                orientation: OrientType::Opposite,
            },
            curve,
            curve_interval: curve.natural_interval(),
            curve_orientation: OrientType::Same,
            curve_zone_tol_3d: CURVE_TOL,
            on_singularity: false,
            singularity_uv: Point2::new(0.0, 0.0),
            uv_space_okay: true,
        };
        sector_classify_curve_on(&k, &mut b, f, &input).unwrap()
    }

    /// [`find_vertex_sector`] at the corner (1, 0), the entry booleans' make-edge and the B-rep
    /// make-edge paths use.
    fn vertex_sector(curve: &Curve) -> VertexSector {
        let k = Kernel::default();
        let mut b = Brep::new();
        let f = square_with_vertexuses(&mut b);
        let ivl = curve.natural_interval();
        find_vertex_sector(
            &k,
            &mut b,
            f,
            FindVertexSectorArgs {
                vertex: VertexId::from_index(1),
                curve,
                uv_curve: None,
                param_at_vertex: ivl.min(),
                param_ivl_end: ivl.max(),
                orientation: OrientType::Same,
                zone_tol_3d: CURVE_TOL,
                validate_sector: true,
                uv_space_okay: true,
            },
        )
        .unwrap()
    }

    /// [`sector_classify_curve_on`] at the corner (1, 0) of the square for a curve of the
    /// default tolerance over `interval`, the square's bottom and right
    /// edges, the ones that meet there, on `edges` where given, over their intervals.
    fn classify_at_corner(
        curve: &Curve,
        interval: Extent1d,
        orientation: OrientType,
        edges: Option<[(Curve, Extent1d); 2]>,
    ) -> SectorClass {
        let k = Kernel::default();
        let mut b = Brep::new();
        let f = square_with_vertexuses(&mut b);
        let (mut bottom_param, mut right_param) = (1.0, 0.0);
        if let Some(edges) = edges {
            (bottom_param, right_param) = (edges[0].1.max(), edges[1].1.min());
            for (i, (edge_curve, interval)) in (0..).zip(edges) {
                let edge = eu_edge(&b, EdgeuseId::from_index(i), OP_SECTOR).unwrap();
                let edge = b.edge_mut(edge).unwrap();
                edge.curve = Some(edge_curve);
                edge.interval = interval;
            }
        }
        let input = SectorClassifyInput {
            eu1: SectorEdgeuse {
                edgeuse: EdgeuseId::from_index(1),
                param: right_param,
                zone_tol_3d: 1e-5,
                orientation: OrientType::Same,
            },
            eu2: SectorEdgeuse {
                edgeuse: EdgeuseId::from_index(0),
                param: bottom_param,
                zone_tol_3d: 1e-5,
                orientation: OrientType::Opposite,
            },
            curve,
            curve_interval: interval,
            curve_orientation: orientation,
            curve_zone_tol_3d: 1e-5,
            on_singularity: false,
            singularity_uv: Point2::new(0.0, 0.0),
            uv_space_okay: true,
        };
        sector_classify_curve_on(&k, &mut b, f, &input).unwrap()
    }

    /// #29866: a curve with a corner at the crossing has two directions there, and the span
    /// that counts is the one its interval runs along. The curve goes through the square's
    /// corner (1, 0): one leg runs up and left into the square (3, 4 and 5 long), the other
    /// comes from below left, so that its direction runs up and right, out of the square.
    #[test]
    fn a_curve_that_turns_at_the_crossing_is_classified_by_its_own_span() {
        let (into, away, at) = ((0.7, 0.4), (0.7, -0.4), (1.0, 0.0));
        // (points, whether the leg into the square is the first span)
        for (points, first) in [([away, at, into], false), ([into, at, away], true)] {
            let curve = polyline(&points);
            for (span, inside) in [(first, true), (!first, false)] {
                let (interval, orientation) = if span {
                    (Extent1d::from_raw(0.0, 0.5), OrientType::Opposite)
                } else {
                    (Extent1d::from_raw(0.5, 1.0), OrientType::Same)
                };
                let r = classify_at_corner(&curve, interval, orientation, None);
                assert_eq!(r.inside, inside, "{points:?}, first span: {span}");
            }
        }
    }

    /// The same for an edge that turns at the crossing. The face's corner at (1, 0) opens
    /// 233 degrees, from the second edge, down and right, to the first, which comes along the
    /// bottom; the first edge's curve goes on straight down. Read from there, that edge would
    /// leave the corner straight up, and the curve, at 127 degrees, would lie past it.
    #[test]
    fn an_edge_that_turns_at_the_crossing_bounds_the_sector_by_its_own_span() {
        let first = polyline(&[(0.0, 0.0), (1.0, 0.0), (1.0, -1.0)]);
        let second = polyline(&[(1.0, 0.0), (1.6, -0.8)]);
        let curve = polyline(&[(1.0, 0.0), (0.4, 0.8)]);
        let unit = Extent1d::from_raw(0.0, 1.0);
        let edges = [(first, unit), (second, unit)];
        let r = classify_at_corner(
            &curve,
            curve.natural_interval(),
            OrientType::Same,
            Some(edges),
        );
        assert!(r.inside, "{r:?}");
    }

    /// #40957: a short curve that leaves the corner (1, 0) square to the face, a hair longer than
    /// the tolerances. Its tangent has no part in the face, so the tangents at the corner do not
    /// settle where it lies: it is stepped along, runs out, and is marked as doubtful.
    #[test]
    fn a_short_curve_that_leaves_across_the_face_is_not_settled_at_the_corner() {
        for up in [1.0, -1.0] {
            // (a spline, as a cut's curve is: a line among lines is read at the corner alone)
            let long = 1.1e-4;
            let points = vec![
                CPoint::new(1.0, 0.0, 0.0, NOW),
                CPoint::new(1.0, 0.0, up * long, NOW),
            ];
            let net = NurbCurve::new(points, 1, vec![0.0, 0.0, long, long]).unwrap();
            let curve = Curve::from(BSplineCurve::from_nurb(net, 3, false));
            let r = classify_at_corner(&curve, curve.natural_interval(), OrientType::Same, None);
            assert!(r.possible_problem, "up {up}: {r:?}");
        }
    }

    /// #41101: the same short curve across the face is not inside the corner's sector, whichever
    /// side of the face it leaves from. Rounding in a spline edge's tangent must not put it inside.
    #[test]
    fn a_short_curve_that_leaves_across_the_face_is_not_inside_the_sector() {
        for up in [1.0, -1.0] {
            let long = 1.1e-4;
            let points = vec![
                CPoint::new(1.0, 0.0, 0.0, NOW),
                CPoint::new(1.0, 0.0, up * long, NOW),
            ];
            let net = NurbCurve::new(points, 1, vec![0.0, 0.0, long, long]).unwrap();
            let curve = Curve::from(BSplineCurve::from_nurb(net, 3, false));
            let r = classify_at_corner(&curve, curve.natural_interval(), OrientType::Same, None);
            assert!(!r.inside, "up {up}: {r:?}");
        }
    }

    /// A curve that runs 2.5e-5 inside the bottom edge and then leaves the face: outside, with no
    /// doubt. Before, the first point past the edge's own tolerance was read inside and certified.
    #[test]
    fn a_curve_within_tolerance_inside_an_edge_that_then_leaves_is_outside() {
        let r = classify(&hugging(1.0, -1.0));
        assert_eq!(
            r,
            SectorClass {
                inside: false,
                possible_problem: false,
                problem: ClassifyProblem::None,
            }
        );
    }

    /// The mirror: 2.5e-5 outside the bottom edge, then into the face: inside, with no doubt.
    #[test]
    fn a_curve_within_tolerance_outside_an_edge_that_then_enters_is_inside() {
        let r = classify(&hugging(-1.0, 1.0));
        assert_eq!(
            r,
            SectorClass {
                inside: true,
                possible_problem: false,
                problem: ClassifyProblem::None,
            }
        );
    }

    /// The same two curves through `FindVertexSector`: no sector for the one that leaves, the
    /// corner's for the one that enters.
    #[test]
    fn find_vertex_sector_takes_the_side_the_curve_leaves_to() {
        let out = vertex_sector(&hugging(1.0, -1.0));
        assert_eq!(out.vertexuse, None, "{out:?}");
        assert!(!out.possible_problem, "{out:?}");
        let into = vertex_sector(&hugging(-1.0, 1.0));
        assert_eq!(into.vertexuse, Some(VertexuseId::from_index(1)), "{into:?}");
        assert!(!into.possible_problem, "{into:?}");
    }

    /// A curve that never parts from the edge (2.5e-5 inside it to its end, 0.1 on): the reading
    /// is still inside, the farthest point's, but it is no proof, and the doubt stands.
    #[test]
    fn a_curve_that_never_parts_from_an_edge_keeps_its_doubt() {
        let r = classify(&polyline(&[(1.0, 0.0), (0.999, OFF), (0.9, OFF)]));
        assert!(r.inside, "{r:?}");
        assert!(r.possible_problem, "{r:?}");
        assert_ne!(r.problem, ClassifyProblem::None, "{r:?}");
    }

    /// The straight-line segment from `a` to `c` on z = 0, a 3D (`dim` 3) or UV (`dim` 2) curve.
    fn segment(a: (f64, f64), c: (f64, f64), dim: u64) -> Curve {
        Curve::from(
            Line::create_line_segment(
                dim,
                Point3::new(a.0, a.1, 0.0),
                Point3::new(c.0, c.1, 0.0),
                None,
            )
            .unwrap(),
        )
    }

    /// The square [-0.5, 0.5]^2 on z = 0 with a sliver notch cut in from its right side to the
    /// vertex (0, 0): its sides run from (0, 0) to (0.5, ±7e-6), 2.8e-5 rad apart, under the
    /// 1e-3 rad of the "too small" rule. One counterclockwise loop of line edges from vertex 0 at
    /// (0, 0), each vertex use listed, tolerances 1e-6.
    fn notched_square(b: &mut Brep) -> FaceId {
        let corners = [
            (0.0, 0.0),
            (0.5, 7e-6),
            (0.5, 0.5),
            (-0.5, 0.5),
            (-0.5, -0.5),
            (0.5, -0.5),
            (0.5, -7e-6),
        ];
        let n = 7u32;
        let s = b.add_shell().unwrap();
        let dom = Extent2d::from_bounds(-1.0, -1.0, 1.0, 1.0);
        let plane = Plane::new(
            Point3::new(0.0, 0.0, 0.0),
            Vec3::X,
            Vec3::Y,
            Vec2::new(1.0, 1.0),
            &dom,
        );
        let f = b
            .add_face_record(Face {
                surface: Some(Surface::from(plane)),
                faceuse: Some(FaceuseId::from_index(0)),
                uv_domain: dom,
                tolerance: 1e-6,
                ..Face::new(s)
            })
            .unwrap();
        for &(x, y) in &corners {
            b.add_vertex_record(Vertex {
                point: Point3::new(x, y, 0.0),
                tolerance: 1e-6,
                ..Vertex::default()
            })
            .unwrap();
        }
        b.add_faceuse_record(Faceuse {
            shell: Some(s),
            face: Some(f),
            mate: None,
            orientation: OrientType::Same,
            loopuses: vec![LoopuseId::from_index(0)],
            ..Faceuse::default()
        })
        .unwrap();
        b.add_loopuse_record(Loopuse {
            faceuse: Some(FaceuseId::from_index(0)),
            loop_: Some(LoopId::from_index(0)),
            mate: None,
            start: LoopuseStart::Edgeuse(Some(EdgeuseId::from_index(0))),
            ..Loopuse::default()
        })
        .unwrap();
        b.add_loop_record(Loop {
            face: f,
            edges: Vec::new(),
            loopuse: Some(LoopuseId::from_index(0)),
        })
        .unwrap();
        for i in 0..n {
            let a = corners[i as usize];
            let c = corners[((i + 1) % n) as usize];
            b.add_edge_record(Edge {
                vertices: [VertexId::from_index(i), VertexId::from_index((i + 1) % n)],
                edgeuses: vec![EdgeuseId::from_index(i)],
                interval: Extent1d::from_min_max(0.0, 1.0),
                tolerance: 1e-6,
                curve: Some(segment(a, c, 3)),
            })
            .unwrap();
            b.add_edgeuse_record(Edgeuse {
                edge: Some(EdgeId::from_index(i)),
                owner: EdgeuseOwner::Loopuse(Some(LoopuseId::from_index(0))),
                ccw: Some(EdgeuseId::from_index((i + 1) % n)),
                cw: Some(EdgeuseId::from_index((i + n - 1) % n)),
                vertexuse: Some(VertexuseId::from_index(i)),
                orientation: OrientType::Same,
                uv_trim_curve: Some(segment(a, c, 2)),
                ..Edgeuse::default()
            })
            .unwrap();
            b.add_vertexuse_record(Vertexuse {
                vertex: Some(VertexId::from_index(i)),
                owner: VertexuseOwner::Edgeuse(Some(EdgeuseId::from_index(i))),
                ..Vertexuse::default()
            })
            .unwrap();
        }
        for i in 0..n {
            b.vertex_mut(VertexId::from_index(i)).unwrap().vertexuses =
                vec![VertexuseId::from_index(i)];
        }
        f
    }

    /// [`find_vertex_sector`] at the notch's tip of [`notched_square`] for the segment from the
    /// tip to `to`: the tip's vertex use when it runs into the face.
    fn notch_tip_sector(to: (f64, f64), uv_space_okay: bool) -> Option<VertexuseId> {
        let k = Kernel::default();
        let mut b = Brep::new();
        let f = notched_square(&mut b);
        let curve = segment((0.0, 0.0), to, 3);
        let ivl = curve.natural_interval();
        find_vertex_sector(
            &k,
            &mut b,
            f,
            FindVertexSectorArgs {
                vertex: VertexId::from_index(0),
                curve: &curve,
                uv_curve: None,
                param_at_vertex: ivl.min(),
                param_ivl_end: ivl.max(),
                orientation: OrientType::Same,
                zone_tol_3d: 1e-5,
                validate_sector: true,
                uv_space_okay,
            },
        )
        .unwrap()
        .vertexuse
    }

    /// The face lies all round the tip of a sliver notch but the notch (#10564): a curve leaving
    /// the tip in any direction but into the notch runs into the face, whose sector there is the
    /// whole turn less 2.8e-5 rad; one into the notch, between its sides, does not. The
    /// "too small to be inside" rule took the unsigned angle between the notch's sides, so it
    /// read the turn as the sliver and left every direction outside.
    #[test]
    fn the_turn_round_a_sliver_notchs_tip_is_inside_and_the_notch_is_not() {
        let tip = Some(VertexuseId::from_index(0));
        for uv in [true, false] {
            for to in [
                (-0.3, 0.0),
                (0.0, 0.3),
                (0.0, -0.3),
                (0.3, 0.17),
                (0.3, 0.016),
                (0.3, -0.0026),
            ] {
                assert_eq!(notch_tip_sector(to, uv), tip, "{to:?}, uv {uv}");
            }
            assert_eq!(
                notch_tip_sector((0.3, 0.0), uv),
                None,
                "into the notch, uv {uv}"
            );
        }
    }

    #[derive(Debug, Clone, Copy, PartialEq)]
    enum H {
        Topo(EntityRef),
        Surface(FaceId),
        Curve(bool),
        EdgeCurve(EdgeId),
        Trim(EdgeuseId),
    }

    impl ClassObject for H {
        fn class_kind(&self) -> ClassObjectKind {
            match self {
                Self::Topo(e) => e.class_kind(),
                Self::Surface(_) => ClassObjectKind::Surface,
                Self::Curve(_) | Self::EdgeCurve(_) | Self::Trim(_) => ClassObjectKind::Curve,
            }
        }
    }

    impl LoopObject for H {
        fn from_loop(l: LoopId) -> Self {
            Self::Topo(EntityRef::Loop(l))
        }

        fn as_loop(&self) -> Option<LoopId> {
            match self {
                Self::Topo(e) => e.as_loop(),
                _ => None,
            }
        }

        fn as_vertex(&self) -> Option<VertexId> {
            match self {
                Self::Topo(e) => e.as_vertex(),
                _ => None,
            }
        }

        fn from_face(f: FaceId) -> Option<Self> {
            Some(Self::Topo(EntityRef::Face(f)))
        }

        fn from_face_surface(f: FaceId) -> Option<Self> {
            Some(Self::Surface(f))
        }

        fn from_classify_curve(uv: bool) -> Option<Self> {
            Some(Self::Curve(uv))
        }

        fn from_topology(t: EntityRef) -> Option<Self> {
            Some(Self::Topo(t))
        }

        fn as_topology(&self) -> Option<EntityRef> {
            match self {
                Self::Topo(t) => Some(*t),
                _ => None,
            }
        }

        fn from_edge_curve(e: EdgeId) -> Option<Self> {
            Some(Self::EdgeCurve(e))
        }

        fn as_edge_curve(&self) -> Option<EdgeId> {
            match self {
                Self::EdgeCurve(e) => Some(*e),
                _ => None,
            }
        }

        fn from_trim_curve(eu: EdgeuseId) -> Option<Self> {
            Some(Self::Trim(eu))
        }

        fn as_trim_curve(&self) -> Option<EdgeuseId> {
            match self {
                Self::Trim(eu) => Some(*eu),
                _ => None,
            }
        }
    }

    #[test]
    fn loop_object_curves_resolve_the_stored_curves() {
        let mut b = Brep::new();
        let f = square(&mut b, 0.0);
        let mut objects: LoopObjectCurves<H> = LoopObjectCurves::new(&b, f).unwrap();
        let line = |x: f64| {
            Curve::from(Line::from_points(
                Point3::new(0.0, 0.0, 0.0),
                Point3::new(x, 1.0, 0.0),
                2,
            ))
        };
        let (h, hu) = objects
            .set_classify_curves(line(1.0), Some(line(2.0)))
            .unwrap();
        assert_eq!((h, hu), (H::Curve(false), Some(H::Curve(true))));
        assert!(ClassGeometry::curve(&objects, h).is_some());
        assert!(ClassGeometry::curve(&objects, H::Curve(true)).is_some());
        // the face's surface and edge curves resolve through the B-rep
        let s = objects.face_surface(f).unwrap();
        assert_eq!(s, H::Surface(f));
        assert!(ClassGeometry::surface(&objects, s).is_some());
        let e = EdgeId::from_index(0);
        let ec = objects.edge_curve(e);
        assert_eq!(ec, H::EdgeCurve(e));
        assert!(ClassGeometry::curve(&objects, ec).is_some());
        assert_eq!(
            objects.vertex(VertexId::from_index(0)),
            H::Topo(EntityRef::Vertex(VertexId::from_index(0)))
        );
        // a later call replaces both
        let (h2, hu2) = objects.set_classify_curves(line(3.0), None).unwrap();
        assert_eq!((h2, hu2), (H::Curve(false), None));
        assert!(objects.classify_uv_curve().is_none());
        // a handle type that cannot name curves cannot make them
        assert!(LoopObjectCurves::<EntityRef>::new(&b, f).is_err());
    }

    #[test]
    fn bisector_target_out_of_range_is_invalid() {
        let k = Kernel::default();
        let mut b = Brep::new();
        let f = square(&mut b, 0.0);
        let props: FaceProps<H> = FaceProps::for_face(f, 0);
        let mut objects: LoopObjectCurves<H> = LoopObjectCurves::new(&b, f).unwrap();
        let mut cc: CurveClassification<H> = CurveClassification::new(&k);
        let r = find_and_classify_loop_bisector(
            &k,
            &b,
            f,
            3,
            &[LoopId::from_index(0)],
            &[],
            &BTreeSet::new(),
            &props,
            &mut objects,
            &mut cc,
        );
        assert!(matches!(r, Err(SolidError::InvalidInput { .. })));
    }

    #[test]
    fn bisector_into_sets_its_outputs_before_failing() {
        // upstream initialises the seam flags (references to the caller's variables)
        // before it fails on the target loop; ClassifyLoops ignores the status and reads
        // them
        let k = Kernel::default();
        let mut b = Brep::new();
        let f = square(&mut b, 0.0);
        let props: FaceProps<H> = FaceProps::for_face(f, 0);
        let mut objects: LoopObjectCurves<H> = LoopObjectCurves::new(&b, f).unwrap();
        let mut cc: CurveClassification<H> = CurveClassification::new(&k);
        let mut out = LoopBisector {
            start_on_seam: true,
            stop_on_seam: true,
            closed_3d: Some(true),
            has_curve: true,
        };
        let r = find_and_classify_loop_bisector_into(
            &k,
            &b,
            f,
            3,
            &[LoopId::from_index(0)],
            &[],
            &BTreeSet::new(),
            &props,
            &mut objects,
            &mut cc,
            &mut out,
        );
        assert!(matches!(r, Err(SolidError::InvalidInput { .. })));
        assert_eq!(
            out,
            LoopBisector {
                start_on_seam: false,
                stop_on_seam: false,
                closed_3d: None,
                has_curve: false,
            }
        );
    }

    #[test]
    fn heal_loop_handles_name_the_bisector_objects() {
        // SmBrep::HealBrep's handles reach the bisector through SetProps_Stage3
        use crate::topology::brep::p1::HealLoopHandle;
        let mut b = Brep::new();
        let f = square(&mut b, 0.0);
        assert!(LoopObjectCurves::<HealLoopHandle>::new(&b, f).is_ok());
    }

    #[test]
    fn wr167_default_mask_membership() {
        let pts = [
            Point3::new(1.0, 0.0, 0.0),
            Point3::new(2.0, 0.0, 0.0),
            Point3::new(3.0, 0.0, 0.0),
            Point3::new(4.0, 0.0, 0.0),
        ];
        for mask in 0u64..16 {
            for (i, &p) in pts.iter().enumerate() {
                assert_eq!(
                    find_element_in_masked_array(&pts, p, mask),
                    mask & (1 << i) != 0,
                    "mask={mask:#x}, i={i}"
                );
            }
            assert!(!find_element_in_masked_array(
                &pts,
                Point3::new(9.0, 0.0, 0.0),
                mask
            ));
        }
        let duplicates = [pts[0], pts[1], pts[0], pts[3]];
        assert!(find_element_in_masked_array(&duplicates, pts[0], 4));
        assert!(!find_element_in_masked_array(&duplicates, pts[0], 2));
        let mut long = vec![pts[0]; 70];
        for i in [63, 64, 69] {
            long[i] = Point3::new(i as f64, 0.0, 0.0);
        }
        assert!(find_element_in_masked_array(&long, long[63], 1u64 << 63));
        assert!(!find_element_in_masked_array(
            &long,
            long[63],
            !(1u64 << 63)
        ));
        for i in [64, 69] {
            assert!(!find_element_in_masked_array(&long, long[i], u64::MAX));
        }
    }

    #[test]
    fn wr167_find_element_in_masked_array_by_bit() {
        let pts = [
            Point3::new(1.0, 0.0, 0.0),
            Point3::new(0.0, 2.0, 0.0),
            Point3::new(-3.0, 0.0, 0.0),
            Point3::new(0.0, -4.0, 0.0),
        ];
        assert_eq!([SS_UMIN, SS_VMIN, SS_UMAX, SS_VMAX], [1, 2, 4, 8]);
        // UMIN must not select either maximum side.
        assert!(!find_element_in_masked_array(&pts, pts[2], SS_UMIN));
        assert!(!find_element_in_masked_array(&pts, pts[3], SS_UMIN));

        // The default matches element `ii` if and only if `(mask & (1 << ii)) != 0`:
        for mask in 0u64..16 {
            for (ii, &pt) in pts.iter().enumerate() {
                let want = (mask & (1u64 << ii)) != 0;
                assert_eq!(
                    find_element_in_masked_array(&pts, pt, mask),
                    want,
                    "mask={mask:#x}, ii={ii}"
                );
            }
        }
        assert!(!find_element_in_masked_array(
            &pts,
            Point3::new(9.0, 9.0, 9.0),
            0xF
        ));

        // Shift bounds safety for indices >= 64 (and bit 63 boundary):
        let mut long = vec![Point3::new(-1.0, -1.0, -1.0); 70];
        let p63 = Point3::new(63.0, 0.0, 0.0);
        let p64 = Point3::new(64.0, 0.0, 0.0);
        let p69 = Point3::new(69.0, 0.0, 0.0);
        long[63] = p63;
        long[64] = p64;
        long[69] = p69;
        assert!(find_element_in_masked_array(&long, p63, 1u64 << 63));
        assert!(!find_element_in_masked_array(&long, p63, !(1u64 << 63)));
        assert!(!find_element_in_masked_array(&long, p64, u64::MAX));
        assert!(!find_element_in_masked_array(&long, p69, u64::MAX));
    }

    #[test]
    fn wr167_bisector_skips_each_masked_pole_edge() {
        use crate::heal::face_props::Tri;

        let mut k_build = Kernel::default();

        // Asymmetric rectangle `[2, 8] x [2, 7]` on the plane `S(u, v) = (u, v, 0)` over
        // `[0, 12] x [0, 11]`, so adjacent edges are perpendicular and their classifying
        // bisectors have distinct start points, midpoints and orthogonal directions.
        let dom = Extent2d::from_bounds(0.0, 0.0, 12.0, 11.0);
        let plane = Plane::new(
            Point3::new(0.0, 0.0, 0.0),
            Vec3::X,
            Vec3::Y,
            Vec2::new(1.0, 1.0),
            &dom,
        );
        let interval = Extent1d::from_min_max(0.0, 1.0);
        let corners = [(2.0, 2.0), (8.0, 2.0), (8.0, 7.0), (2.0, 7.0)];
        let curves = (0..4)
            .map(|i| {
                let (x0, y0) = corners[i];
                let (x1, y1) = corners[(i + 1) % 4];
                Curve::from(
                    Line::create_line_segment(
                        3,
                        Point3::new(x0, y0, 0.0),
                        Point3::new(x1, y1, 0.0),
                        Some(&interval),
                    )
                    .unwrap(),
                )
            })
            .collect();
        let b =
            trim_surface_with_3d_curves(&mut k_build, Surface::from(plane), &[4], curves).unwrap();
        let faces = crate::topology::brep::p1::faces(&b, None).unwrap();
        assert_eq!(faces.len(), 1);
        let f = faces[0];
        let loops = crate::topology::face::p2::loops(&b, f, false, None).unwrap();
        assert_eq!(loops.len(), 1);
        let tgt_loop = loops[0];
        let tgt_lu = b.loop_(tgt_loop).unwrap().loopuse.unwrap();
        let eus = loopuse::edgeuses(&b, tgt_lu, None, None).unwrap();
        assert_eq!(eus.len(), 4);

        let edge_midpoint = |eu: EdgeuseId| -> Point3 {
            let e = eu1::edge(&b, eu).unwrap().unwrap();
            let rec = b.edge(e).unwrap();
            rec.curve
                .as_ref()
                .unwrap()
                .evaluate_point(&k_build, rec.interval.mid())
                .unwrap()
        };
        let mid0 = edge_midpoint(eus[0]);
        let mid1 = edge_midpoint(eus[1]);
        assert!((mid0 - mid1).length() > 3.0);

        let run_case = |poles: u64, pole_points: [Point3; 4]| -> (Point3, Point3, Vec3) {
            let k = Kernel::default();
            let mut props: FaceProps<H> = FaceProps::for_face(f, 0);
            props.closed_u = Tri::False;
            props.closed_v = Tri::False;
            props.zone_tol_3d = b.face(f).unwrap().tolerance;
            props.poles = poles;
            props.pole_points = pole_points.to_vec();

            let mut objects: LoopObjectCurves<H> = LoopObjectCurves::new(&b, f).unwrap();
            let mut cc: CurveClassification<H> = CurveClassification::new(&k);
            let out = find_and_classify_loop_bisector(
                &k,
                &b,
                f,
                0,
                &[tgt_loop],
                &[ClassifyLoopIo::default()],
                &BTreeSet::new(),
                &props,
                &mut objects,
                &mut cc,
            )
            .unwrap();
            assert!(out.has_curve);
            assert_eq!(out.closed_3d, Some(false));
            assert!(cc.size() >= 1);

            let crv = objects.classify_curve().unwrap();
            let ivl = crv.natural_interval();
            let p_start = crv.evaluate_point(&k, ivl.min()).unwrap();
            let p_mid = crv.evaluate_point(&k, ivl.mid()).unwrap();
            let p_end = crv.evaluate_point(&k, ivl.max()).unwrap();
            let dir = (p_end - p_start).unitize().unwrap();
            (p_start, p_mid, dir)
        };

        let far = Point3::new(-99.0, -99.0, 0.0);

        // Each singular side selects its own pole and skips edge 0 for edge 1.
        for (slot, side_mask) in [(0, SS_UMIN), (1, SS_VMIN), (2, SS_UMAX), (3, SS_VMAX)] {
            let mut poles_arr = [far; 4];
            poles_arr[slot] = mid0;
            let (start, _, dir) = run_case(side_mask, poles_arr);
            assert!((mid1 - start).cross(dir).length() < 1e-9);
            assert!((mid0 - start).cross(dir).length() > 2.0);
        }

        // UMIN alone must not select the UMAX or VMAX pole slot.
        for slot in [2usize, 3] {
            let mut poles_arr = [far; 4];
            poles_arr[slot] = mid0;
            let (start, _, dir) = run_case(SS_UMIN, poles_arr);
            assert!((mid0 - start).cross(dir).length() < 1e-9);
            assert!((mid1 - start).cross(dir).length() > 2.0);
        }
    }

    #[test]
    fn is_between_is_open() {
        assert!(is_between(1.0, 0.0, 2.0));
        assert!(is_between(1.0, 2.0, 0.0));
        assert!(!is_between(0.0, 0.0, 2.0));
        assert!(!is_between(2.0, 0.0, 2.0));
    }

    #[test]
    fn project_is_double_cross() {
        let p = Vec3::new(0.0, 0.0, 1.0);
        let v = Vec3::new(1.0, 2.0, 3.0);
        assert_eq!(project(p, v), Vec3::new(1.0, 2.0, 0.0));
    }

    #[test]
    fn classify_problem_codes() {
        assert_eq!(ClassifyProblem::None as i32, 0);
        assert_eq!(ClassifyProblem::UnresolvedClassification as i32, 7);
    }

    /// A face on `surface` over `dom` made by `MakeFaceWithCurves` from UV loops: an outer
    /// rectangle `outer` (fractions of `dom`, counter-clockwise) and clockwise circles
    /// `holes` (`(u, v, r)` in fractions, `r` of the shorter side).
    fn face_with_holes(
        k: &mut Kernel,
        surface: Surface,
        dom: &Extent2d,
        outer: [f64; 4],
        holes: &[(f64, f64, f64)],
    ) -> (Brep, FaceId) {
        use crate::geom::axis2_placement::Axis2Placement;
        use crate::nurbs::b_spline_curve::{BSplineCurve, NurbCircleParam};
        use crate::topology::brep::p2::ArenaNotifyState;
        use crate::topology::brep::p7::{make_face_with_curves, FaceCurvesInput};
        use crate::topology::brep_cache::{arena_identity, CacheObject};
        let at = |a: f64, c: f64| {
            Point3::new(
                dom.min().x + a * dom.x_length(),
                dom.min().y + c * dom.y_length(),
                0.0,
            )
        };
        let [u0, v0, u1, v1] = outer;
        let corners = [at(u0, v0), at(u1, v0), at(u1, v1), at(u0, v1)];
        let mut uv = Vec::new();
        let mut orientations = Vec::new();
        for i in 0..4 {
            uv.push(Curve::from(
                BSplineCurve::create_line_segment(2, corners[i], corners[(i + 1) % 4]).unwrap(),
            ));
            orientations.push(OrientType::Same);
        }
        let side = dom.x_length().min(dom.y_length());
        for &(a, c, r) in holes {
            let mut frame = Axis2Placement::default();
            frame.set_canonical(at(a, c), Vec3::X, Vec3::Y).unwrap();
            uv.push(Curve::from(
                BSplineCurve::create_circle_segment(
                    2,
                    &frame,
                    r * side,
                    0.0,
                    360.0,
                    NurbCircleParam::Quadratic,
                )
                .unwrap(),
            ));
            orientations.push(OrientType::Opposite);
        }
        let mut loops = vec![4];
        loops.extend(holes.iter().map(|_| 1));
        let input = FaceCurvesInput {
            loops,
            curves_3d: None,
            uv_curves: Some(uv),
            orientations,
            loop_points: Vec::new(),
        };
        let mut b = Brep::new_with_infinite_region().unwrap();
        let region = b.infinite_region();
        let made = {
            let mut state = ArenaNotifyState::new(&b);
            let this_face = |face| arena_identity(CacheObject::Face(face));
            let mut env = state.env(None);
            make_face_with_curves(
                k,
                &mut b,
                region,
                input,
                surface,
                dom,
                OrientType::Same,
                None,
                &this_face,
                &mut env,
            )
            .unwrap()
        };
        (b, made.face.unwrap())
    }

    /// The loop of `f` that winds `uv` clockwise: the hole around it. (The probes avoid the
    /// circles' centres, which `ContainsUVPoint` reads as on the boundary.)
    fn hole_around(k: &Kernel, b: &mut Brep, f: FaceId, uv: Point2) -> LoopId {
        for l in crate::topology::face::p2::loops(b, f, false, None).unwrap() {
            let c = contains_uv_point(k, b, l, None, uv, 1e-6).unwrap();
            if c.containment == PointContainment::Inside && c.orientation == OrientType::Opposite {
                return l;
            }
        }
        panic!("no hole around {uv:?}");
    }

    /// #15247: a point beside one hole is held by the face only when the outer loop winds
    /// it and no other hole does: between two holes 0.02 apart, a point just outside the
    /// first lies in the second and is not held; past the outer loop nothing is held.
    #[test]
    fn a_point_beside_a_hole_is_in_the_face_only_outside_every_other_loop() {
        let mut k = Kernel::default();
        let dom = Extent2d::from_bounds(0.0, 0.0, 1.0, 1.0);
        let plane = Plane::new(
            Point3::new(0.0, 0.0, 0.0),
            Vec3::X,
            Vec3::Y,
            Vec2::new(1.0, 1.0),
            &dom,
        );
        let (mut b, f) = face_with_holes(
            &mut k,
            Surface::from(plane),
            &dom,
            [0.05, 0.05, 0.95, 0.95],
            &[(0.3, 0.5, 0.1), (0.52, 0.5, 0.1)],
        );
        let first = hole_around(&k, &mut b, f, Point2::new(0.33, 0.51));
        let holds = |b: &mut Brep, u: f64, v: f64| {
            holds_point_beside_hole(&k, b, f, first, Point2::new(u, v), 1e-6).unwrap()
        };
        // between the holes (the second spans u 0.42..0.62)
        assert!(holds(&mut b, 0.41, 0.5));
        // inside the second hole
        assert!(!holds(&mut b, 0.45, 0.5));
        // inside the first hole
        assert!(!holds(&mut b, 0.33, 0.51));
        // past the outer loop (u 0.05..0.95)
        assert!(!holds(&mut b, 0.97, 0.5));
        assert!(holds(&mut b, 0.8, 0.8));
    }

    /// #15247: on a cylinder, points are read in each loop's period. A second hole's trims
    /// lie a period past the face's domain (centred at 1.1 of the period): the point at 0.11,
    /// in that hole on the cylinder, is not held, though the hole winds it only at 1.11, so
    /// the test fails if inner loops are not moved. The point at -0.05 (the copy of 0.95 a
    /// drop onto the closed surface may return) lies in the hole at 0.94 and is not held; the
    /// point at -0.5 lies in the face and is held, though the outer loop winds it only at
    /// 0.5, so that fails if the outer loop is not moved.
    #[test]
    fn a_point_a_period_away_is_read_in_each_loops_period() {
        use crate::geom::axis2_placement::Axis2Placement;
        use crate::surface::cone::Cone;
        let mut k = Kernel::default();
        let surface = Surface::from(
            Cone::create_canonical_cylinder(&k, &Axis2Placement::default(), 1.0).unwrap(),
        );
        let natural = surface.natural_uv_domain_with_nurb(&k).unwrap();
        let period = natural.x_length();
        let dom = Extent2d::from_bounds(natural.min().x, 0.0, natural.max().x, period);
        let (mut b, f) = face_with_holes(
            &mut k,
            surface,
            &dom,
            [0.0, 0.05, 1.0, 0.95],
            &[(0.94, 0.5, 0.05), (0.1, 0.3, 0.04)],
        );
        let u = |a: f64| natural.min().x + a * period;
        let hole = hole_around(&k, &mut b, f, Point2::new(u(0.95), 0.51 * period));
        let holds = |b: &mut Brep, a: f64| {
            holds_point_beside_hole(&k, b, f, hole, Point2::new(u(a), 0.51 * period), 1e-6).unwrap()
        };
        // the second hole's trim stored a period on (the circle about 1.1 of the period): read
        // where it is, the point at 0.11 is outside it, and it is moved there
        let beyond = hole_around(&k, &mut b, f, Point2::new(u(0.11), 0.31 * period));
        {
            use crate::geom::axis2_placement::Axis2Placement as Frame;
            use crate::nurbs::b_spline_curve::{BSplineCurve, NurbCircleParam};
            let eu = loopuse::loop_edgeuses(&b, beyond).unwrap()[0];
            let mut frame = Frame::default();
            frame
                .set_canonical(Point3::new(u(1.1), 0.3 * period, 0.0), Vec3::X, Vec3::Y)
                .unwrap();
            let circle = BSplineCurve::create_circle_segment(
                2,
                &frame,
                0.04 * period,
                0.0,
                360.0,
                NurbCircleParam::Quadratic,
            )
            .unwrap();
            b.edgeuse_mut(eu).unwrap().uv_trim_curve = Some(Curve::from(circle));
        }
        let at = Point2::new(u(0.11), 0.31 * period);
        let c = contains_uv_point(&k, &mut b, beyond, None, at, 1e-6).unwrap();
        assert_eq!(c.containment, PointContainment::Outside);
        let moved = into_loop_period(&k, &b, beyond, at, (Some(period), None)).unwrap();
        assert!((moved.x - u(1.11)).abs() < 1e-9, "{moved:?}");
        assert!(!holds_point_beside_hole(&k, &mut b, f, hole, at, 1e-6).unwrap());
        assert!(!holds(&mut b, -0.05));
        assert!(holds(&mut b, 0.5));
        // a point of the face one period away is held: each loop reads it in its period
        assert!(holds(&mut b, -0.5));
        // read without moving it, the hole does not wind the point
        let c = contains_uv_point(
            &k,
            &mut b,
            hole,
            None,
            Point2::new(u(-0.05), 0.51 * period),
            1e-6,
        )
        .unwrap();
        assert_eq!(c.containment, PointContainment::Outside);
    }

    /// tangency-labs/solidcraft#22578: a cylinder's side face meets each of its two seam
    /// vertices in two sectors, one on each side of the seam, a period apart in u at the same
    /// v; each of its caps meets the vertex in one sector, and has no other.
    #[test]
    fn a_seam_vertex_has_a_sector_on_each_side_of_the_seam() {
        use crate::primitive::api_primitives::create_cylinder;
        use crate::topology::brep::p1 as bp;
        let mut k = Kernel::default();
        let mut b = create_cylinder(&mut k, Point3::new(0.0, 0.0, 0.0), 3.0, 10.0).unwrap();
        let mut seen = [0usize; 2];
        for v in bp::vertices(&b, None).unwrap() {
            for vu in crate::topology::vertex::vertexuses(&b, v).unwrap() {
                let Some(fu) = vertexuse::faceuse(&b, vu).unwrap() else {
                    continue;
                };
                let f = eu1::faceuse_face(&b, fu).unwrap().unwrap();
                let surface = b.face(f).unwrap().surface.clone().unwrap();
                let own = vertexuse::compute_uv_point(&k, &mut b, vu, true).unwrap();
                let others = other_sector_uvs(&k, &mut b, vu).unwrap().unwrap();
                if matches!(surface.kind(), SurfaceKind::Plane(_)) {
                    assert!(others.is_empty(), "{others:?}");
                    seen[0] += 1;
                } else {
                    let period = surface.natural_uv_domain_with_nurb(&k).unwrap().x_length();
                    assert_eq!(others.len(), 1, "{others:?}");
                    assert!(((others[0].x - own.x).abs() - period).abs() < 1e-12 * period);
                    assert_eq!(others[0].y, own.y);
                    seen[1] += 1;
                }
            }
        }
        // two vertices, each on both caps' two face uses and twice on each of the side's two
        assert_eq!(seen, [4, 8]);
    }

    #[test]
    fn a_zero_vectors_status_keeps_the_operations_error() {
        let unit = Vec3::ZERO.unitize().unwrap_err();
        let e = unitize_ser(Vec3::ZERO, OP_SECTOR).unwrap_err();
        assert_eq!(e.query_failure(), Some(&QueryFailure::ZeroLengthVector));
        assert_eq!(e.sm_status(), Some(crate::error::SM_ERR_INVALID_INPUT));
        assert_eq!(e.cause(), Some(&unit));
        let angle = Vec3::ZERO.angle_between(Vec3::X).unwrap_err();
        let e = angle_ser(Vec3::ZERO, Vec3::X, OP_SECTOR).unwrap_err();
        assert_eq!(e.query_failure(), Some(&QueryFailure::ZeroLengthVector));
        assert_eq!(e.cause(), Some(&angle));
    }

    /// #22664: a cone or cylinder face is a ruled surface whose rulings are straight
    /// line segments, so its directed extrema lie on its boundary edges (or apex) and
    /// its tight bounding box needs no `face_directed_max` global surface solves.
    #[test]
    fn tight_box_of_cone_and_cylinder_faces_uses_no_global_solves() {
        use crate::primitive::api_primitives::{
            create_cone, create_cylinder, create_partial_cone, create_partial_cylinder,
        };
        let mut k = Kernel::default();
        let c30 = det::cos(30.0_f64.to_radians());
        let s30 = det::sin(30.0_f64.to_radians());
        let c120 = det::cos(120.0_f64.to_radians());
        let cases: [(&str, Brep, [f64; 6]); 5] = [
            (
                "full cone with apex",
                create_cone(&mut k, Point3::ZERO, 5.0, 0.0, 10.0).unwrap(),
                [-5.0, -5.0, 0.0, 5.0, 5.0, 10.0],
            ),
            (
                "truncated cone",
                create_cone(&mut k, Point3::ZERO, 5.0, 2.0, 10.0).unwrap(),
                [-5.0, -5.0, 0.0, 5.0, 5.0, 10.0],
            ),
            (
                "partial cone 30..120 deg",
                create_partial_cone(&mut k, Point3::ZERO, 5.0, 2.0, 10.0, 30.0, 120.0).unwrap(),
                [5.0 * c120, 2.0 * s30, 0.0, 5.0 * c30, 5.0, 10.0],
            ),
            (
                "full cylinder",
                create_cylinder(&mut k, Point3::ZERO, 5.0, 10.0).unwrap(),
                [-5.0, -5.0, 0.0, 5.0, 5.0, 10.0],
            ),
            (
                "partial cylinder 30..120 deg",
                create_partial_cylinder(&mut k, Point3::ZERO, 5.0, 10.0, 30.0, 120.0).unwrap(),
                [5.0 * c120, 5.0 * s30, 0.0, 5.0 * c30, 5.0, 10.0],
            ),
        ];
        for (label, brep, want) in cases {
            let faces = crate::topology::brep::p1::faces(&brep, None).unwrap();
            let side = faces
                .into_iter()
                .find(|&f| {
                    matches!(
                        brep.face(f).unwrap().surface.as_ref().map(Surface::kind),
                        Some(SurfaceKind::Cone(_))
                    )
                })
                .unwrap();
            let before = k.work_counters.face_extreme_control_points();
            let bx = calculate_tight_bounding_box(&k, &brep, side).unwrap();
            let used = k.work_counters.face_extreme_control_points() - before;
            let (lo, hi) = (bx.min(), bx.max());
            let got = [lo.x, lo.y, lo.z, hi.x, hi.y, hi.z];
            for (g, w) in got.iter().zip(want.iter()) {
                assert!((g - w).abs() <= 1e-6, "{label}: {got:?} vs {want:?}");
            }
            assert_eq!(
                used, 0,
                "{label}: expected 0 face_extreme_control_points, got {used}"
            );
        }
    }

    /// #24861: a whole sphere's tight bounding box is `[O - r, O + r]^3` regardless of how
    /// its axis is tilted (especially 1°..25° and 65°..89° where the coarse 5-point v grid
    /// landed on the pole), and needs zero `face_directed_max` global surface solves.
    /// Also checks a trimmed hemisphere and a partial sphere across arbitrary tilts.
    #[test]
    fn tight_box_of_tilted_and_partial_sphere_faces_is_exact_without_global_solves() {
        use crate::geom::axis2_placement::Axis2Placement;
        use crate::primitive::api_primitives::{create_partial_sphere, create_sphere};
        use crate::topology::brep::p1::faces;
        use crate::topology::brep::p5::transform;

        let mut k = Kernel::default();
        let r = 5.0;

        // 1. Whole sphere tilted across 0..90 deg in the yz plane (including 1, 18, 20, 25,
        // 65, 89 deg from #24861) plus a general 3D tilt (off every coordinate plane).
        let mut frames = Vec::new();
        for deg in [
            0.0_f64, 1.0, 5.0, 18.0, 20.0, 25.0, 30.0, 45.0, 65.0, 89.0, 90.0,
        ] {
            let rad = deg.to_radians();
            let x = Vec3::X;
            let z = Vec3::new(0.0, det::sin(rad), det::cos(rad));
            let y = z.cross(x);
            let mut f = Axis2Placement::default();
            f.set_canonical(Point3::ZERO, x, y).unwrap();
            frames.push((format!("tilt {deg} deg"), f));
        }
        {
            let z = Vec3::new(0.2, 0.3, 0.9327379053088815).unitize().unwrap();
            let x = Vec3::Y.cross(z).unitize().unwrap();
            let y = z.cross(x);
            let mut f = Axis2Placement::default();
            f.set_canonical(Point3::new(10.0, -3.0, 4.0), x, y).unwrap();
            frames.push(("3d tilted translated".to_string(), f));
        }

        for (label, frame) in &frames {
            let mut b = create_sphere(&mut k, Point3::ZERO, r).unwrap();
            transform(&mut k, &mut b, frame, None, false).unwrap();
            let f = faces(&b, None).unwrap()[0];
            let origin = frame.origin();

            let before = k.work_counters.face_extreme_control_points();
            let face_bx = calculate_tight_bounding_box(&k, &b, f).unwrap();
            let brep_bx = crate::query::brep::calculate_tight_bounding_box(&k, &b).unwrap();
            let used = k.work_counters.face_extreme_control_points() - before;

            let want_lo = [origin.x - r, origin.y - r, origin.z - r];
            let want_hi = [origin.x + r, origin.y + r, origin.z + r];
            for (tag, bx) in [("face", face_bx), ("brep", brep_bx)] {
                for axis in 0..3 {
                    assert!(
                        (bx.min_at(axis) - want_lo[axis]).abs() <= 1e-9,
                        "{label} ({tag}) min[{axis}]: got {}, want {}",
                        bx.min_at(axis),
                        want_lo[axis]
                    );
                    assert!(
                        (bx.max_at(axis) - want_hi[axis]).abs() <= 1e-9,
                        "{label} ({tag}) max[{axis}]: got {}, want {}",
                        bx.max_at(axis),
                        want_hi[axis]
                    );
                }
            }
            assert_eq!(
                used, 0,
                "{label}: expected 0 face_extreme_control_points, got {used}"
            );
        }

        // 2. Partial sphere sector (u in [0, 150], v in [-90, 90], radius 5) — must not
        // include cardinal points outside the sector (e.g. -y or -x past 150°).
        let b = create_partial_sphere(&mut k, Point3::ZERO, r, 0.0, 150.0).unwrap();
        let side = faces(&b, None)
            .unwrap()
            .into_iter()
            .find(|&f| {
                matches!(
                    b.face(f).unwrap().surface.as_ref().map(Surface::kind),
                    Some(SurfaceKind::Sphere(_))
                )
            })
            .unwrap();
        let before = k.work_counters.face_extreme_control_points();
        let bx = calculate_tight_bounding_box(&k, &b, side).unwrap();
        let used = k.work_counters.face_extreme_control_points() - before;
        let want_lo = [r * det::cos(150.0_f64.to_radians()), 0.0, -r];
        let want_hi = [r, r, r];
        for axis in 0..3 {
            assert!(
                (bx.min_at(axis) - want_lo[axis]).abs() <= 1e-9,
                "partial sphere min[{axis}]: got {}, want {}",
                bx.min_at(axis),
                want_lo[axis]
            );
            assert!(
                (bx.max_at(axis) - want_hi[axis]).abs() <= 1e-9,
                "partial sphere max[{axis}]: got {}, want {}",
                bx.max_at(axis),
                want_hi[axis]
            );
        }
        assert_eq!(used, 0, "partial sphere used {used} control points");
    }

    /// #24861: `face_directed_max` on a tilted sphere (bypassing `sphere_tight_box_complete`)
    /// also finds the exact maximum `5.0`, because `Signed3dDirectedMaximize` steps off the
    /// singular north pole instead of returning it unconverged.
    #[test]
    fn directed_maxes_beside_are_the_searches_one_after_another() {
        use crate::geom::axis2_placement::Axis2Placement;
        use crate::primitive::api_primitives::create_sphere;
        use crate::topology::brep::p1::faces;
        use crate::topology::brep::p5::transform;

        let mut k = Kernel::default();
        let rad = 20.0_f64.to_radians();
        let z = Vec3::new(0.0, det::sin(rad), det::cos(rad));
        let y = z.cross(Vec3::X);
        let mut frame = Axis2Placement::default();
        frame.set_canonical(Point3::ZERO, Vec3::X, y).unwrap();
        let mut b = create_sphere(&mut k, Point3::ZERO, 5.0).unwrap();
        transform(&mut k, &mut b, &frame, None, false).unwrap();
        let f = faces(&b, None).unwrap()[0];
        let surface = b.face(f).unwrap().surface.clone().unwrap();
        let dom = b.face(f).unwrap().uv_domain;
        let tol = zone_tol3d(&k, b.face(f).unwrap().tolerance);
        let starts = [
            (Vec3::X, 0.0),
            (-Vec3::X, 0.0),
            (Vec3::Y, 0.0),
            (-Vec3::Y, 0.0),
            (Vec3::Z, 0.0),
            (-Vec3::Z, 0.0),
        ];
        let Some(beside) = directed_maxes_beside(&k, &b, f, &dom, tol, &starts) else {
            // (one core, or another test's call holds the workers)
            return;
        };
        let mut lb = LazyBrep::from(&b);
        for (got, &(dir, best)) in beside.iter().zip(&starts) {
            let here = face_directed_max(&k, &mut lb, f, &surface, &dom, tol, dir, best).unwrap();
            assert_eq!(got.to_bits(), here.to_bits(), "{dir:?}");
        }
    }

    #[test]
    fn face_directed_max_on_tilted_sphere_escapes_pole_to_find_maximum() {
        use crate::geom::axis2_placement::Axis2Placement;
        use crate::primitive::api_primitives::create_sphere;
        use crate::topology::brep::p1::faces;
        use crate::topology::brep::p5::transform;

        let mut k = Kernel::default();
        for deg in [1.0_f64, 18.0, 20.0, 25.0] {
            let rad = deg.to_radians();
            let z = Vec3::new(0.0, det::sin(rad), det::cos(rad));
            let y = z.cross(Vec3::X);
            let mut frame = Axis2Placement::default();
            frame.set_canonical(Point3::ZERO, Vec3::X, y).unwrap();

            let mut b = create_sphere(&mut k, Point3::ZERO, 5.0).unwrap();
            transform(&mut k, &mut b, &frame, None, false).unwrap();
            let f = faces(&b, None).unwrap()[0];
            let surface = b.face(f).unwrap().surface.clone().unwrap();
            let dom = b.face(f).unwrap().uv_domain;
            let tol = zone_tol3d(&k, b.face(f).unwrap().tolerance);
            let pole_z = 5.0 * det::cos(rad);

            let mut lb = LazyBrep::from(&b);
            let got =
                face_directed_max(&k, &mut lb, f, &surface, &dom, tol, Vec3::Z, pole_z).unwrap();
            assert!(
                (got - 5.0).abs() <= 1e-9,
                "deg={deg}: face_directed_max returned {got}, want 5.0"
            );
        }
    }
}
