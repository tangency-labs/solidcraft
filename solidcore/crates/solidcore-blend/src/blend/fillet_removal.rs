//! Fillet removal: deleting a four-sided fillet face and closing the hole with the
//! sharp edge where its tangent faces meet.
//!
//! Upstream: `source/SMLib/src/SmFilletRemoval.cpp`, `source/SMLib/inc/SmFilletRemoval.h`;
//! co-ported `SmEdge::SetTrimCurve` (`SmEdge.cpp`; `SmEdge::Replace3DCurve` in `topology::edge`),
//! `SmBrep::GlueEdges` (`SmBrep.cpp`) and the `UpdateAnalyticalDomain` dispatch of the
//! `SmBSplineSurface` kinds (`SmSurface.h`, `SmPlane.h`).
//!
//! | Rust                                         | Upstream                                         |
//! |----------------------------------------------|--------------------------------------------------|
//! | [`delete_fillet_face`]                       | `SmBrep::DeleteFilletFace`                       |
//! | [`FilletRemoval`]                            | `SmFilletRemoval`                                |
//! | [`FilletRemoval::new`]                       | `SmFilletRemoval::SmFilletRemoval`               |
//! | [`FilletRemoval::remove_face`]               | `SmFilletRemoval::RemoveFace`                    |
//! | `collect_fillet_topology` (private)          | `SmFilletRemoval::CollectFilletTopology`         |
//! | `calc_new_corner_vertices` (private)         | `SmFilletRemoval::CalcNewCornerVertices`         |
//! | `find_side_edge_extensions` (private)        | `SmFilletRemoval::FindSideEdgeExtensions`        |
//! | `intersect_tangent_surfaces` (private)       | `SmFilletRemoval::IntersectTangentSurfaces`      |
//! | `do_removal` (private)                       | `SmFilletRemoval::DoRemoval`                     |
//! | [`FilletCornerInfo`]                         | `SmFilletCornerInfo`                             |
//! | [`move_vtx_and_edge_to_adjacent_face`]       | `SmFaceRemoval::MoveVtxAndEdgeToAdjacentFace`    |
//! | [`set_trim_curve`]                           | `SmEdge::SetTrimCurve`                           |
//! | `topology::edge::replace_3d_curve` (shared)  | `SmEdge::Replace3DCurve`                         |
//! | [`glue_edges`]                               | `SmBrep::GlueEdges`                              |
//! | [`update_analytical_domain`]                 | `SmSurface::UpdateAnalyticalDomain` (virtual)    |
//! | [`FilletRemoval::set_exact_only`], [`FilletRemoval::not_exact`], [`FilletRemoval::sharp_edge`] | the fork's `SetExactOnly`, `NotExact`, `GetSharpEdge` (WR-606, not upstream) |
//!
//! Deviations:
//! - **Object model.** `SmFaceRemoval` (an abstract base with one derived class) is not
//!   a separate type: its member `MoveVtxAndEdgeToAdjacentFace` is the free function
//!   [`move_vtx_and_edge_to_adjacent_face`]. The faces, edges and vertices are ids of
//!   the B-rep the removal edits, which every method takes; the curves the removal
//!   computes are owned values moved into the B-rep where upstream hands it pointers.
//! - **Out-of-bounds evaluation.** Upstream turns on `m_bOutOfBoundsEnabled` of the
//!   B-rep's own surfaces for its intersections and restores it; the port intersects
//!   evaluation copies of the surfaces with the flag on, leaving the B-rep's surfaces
//!   alone.
//! - **Chamfers (not upstream).** [`delete_fillet_face`] also removes a chamfer:
//!   four-sided ([`chamfer_sides`]), or a ring whose closed rails are not tangent.
//! - **An end touching a tangent face (not upstream).** Where the end face touches a tangent
//!   face along their side edge (a box's side in its cylinder's tangent plane), the new
//!   corner is where that edge's curve crosses the other tangent surface
//!   (`corner_on_touching_side`), not the srf/srf/srf intersection, which is singular there
//!   and finds no corner.
//! - **An elliptical side edge running on (not upstream).** A side edge that is an arc of an
//!   ellipse (a sloping wall's section of the next round) and stops short of the new corner
//!   runs on along its own ellipse, except in exact-only mode, which refuses it.
//! - **A circular side edge running on (not upstream).** A side edge that is an arc and
//!   stops short of the new corner runs on along its own circle where the corner lies on
//!   it (a bottom round's arc on a wall, cut short by an upright round in a pocket's
//!   corner), instead of the end and tangent faces' fitted intersection, which upstream
//!   joins to the arc and the port cannot join to a circle.
//! - **Ring fillets (not upstream).** [`delete_fillet_face`] hands a ring fillet to
//!   [`ring::RingFilletRemoval`] (WR-605, the SolidCraft fork's tangency-labs/smlib
//!   52bfef0; formerly `Kernel::fixes.fillet_removal_takes_ring_fillets`); upstream
//!   refuses it.
//! - **Notifications.** Each B-rep edit notifies through the kernel's callbacks
//!   (`with_kernel_callbacks`), one edit at a time, as upstream's objects notify their
//!   context.
//! - **Cached topology.** After `MoveVtxAndEdgeToAdjacentFace` relinks edge uses and
//!   vertex uses directly, and before [`delete_fillet_face`] returns, the port's cached
//!   topology fields are refreshed (`Brep::refresh_cached_topology`; upstream has no such
//!   fields).
//! - **Null pointers.** Where upstream dereferences `NULL` the port names what is
//!   missing: an edge's curve, a face's surface or an edge's vertex as the body's
//!   ([`crate::error::blend::BlendFailure::EdgeWithoutCurve`],
//!   [`crate::error::blend::BlendFailure::FaceHasNoSurface`],
//!   [`crate::error::blend::BlendFailure::EdgeWithoutVertices`]), a link of the topology
//!   it walks ([`crate::error::blend::BlendFailure::RemovalInputMissing`]), and an object
//!   the removal holds or has checked as a defect
//!   ([`crate::error::blend::BlendFailure::Defect`]), each keeping `SM_ERR_NULL_POINTER`.
//!   An absent or mismatched argument of a public function is a named stop of kind
//!   [`crate::error::ErrorKind::InvalidInput`]
//!   ([`crate::error::blend::BlendFailure::RemovalStopped`]).
//! - **Curve owners.** A curve the removal installs is owned under its edge's
//!   [`Brep::owner_identity`], the identity the B-rep check compares (`SetOwner(pEdge)`),
//!   and `ValidateGeometry` checks it under the same identities. `SetCurve` records the
//!   edit's identity of the edge, which a B-rep its caller names
//!   ([`NamingScheme::Caller`](crate::topology::NamingScheme::Caller)) owns the edge's
//!   geometry by from then on. So the new edge's curve is owned once `SetCurve` has
//!   installed it, as upstream; the end edges' curves are owned again after
//!   `replace_3d_curve`, and the side edges' run-on curves are named by the edit's
//!   identity itself, the key `SetCurve` records.
//! - **Exact only (not upstream).** WR-606, the SolidCraft fork's tangency-labs/smlib
//!   5b0534b: [`FilletRemoval::set_exact_only`] (off by default; [`delete_fillet_face`]
//!   never sets it) makes the removal refuse what SMLib would only approximate. A side
//!   edge that stops short of a new corner runs on along its own line (its end span
//!   continued) instead of a fitted intersection of its faces. A curved side edge, a
//!   corner of more than three edges, or a face other than a plane whose new corner lies
//!   outside its surface's natural domain fails the removal before the B-rep changes.
//!   The fork installs the run-on curve with `SetCurve` and then sets its owner; the
//!   port names it by the edit's identity first, which `SetCurve` then records (the same
//!   owner).
//! - **Tangent planes continued (not upstream).** The intersection that finds the new edge
//!   takes each tangent plane continued over the domain it searches (its analytic domain
//!   grown), in every mode: the intersector keeps to a surface's natural domain, and a plane
//!   made at its face's size (an extruded side, or a plane imported from a STEP file) would
//!   stop the trace at the old corner, a new edge of no length (WR-606 did it in exact-only
//!   mode alone).
//! - **The analytic domain is the net's (not upstream).** Upstream sets a grown face's analytic
//!   domain to the face's, though a net that runs past the face stays as it is: a cylinder
//!   then evaluates at other heights than its net, and a trim made on it later lies apart from
//!   its edge.
//! - **Doubled ends taken out (not upstream).** At a corner of more than three edges the end
//!   edge stays, now where the end and tangent faces meet, and can lie on the end face's next
//!   edge: the upright edge of a wall that ends at the plate's own side, which the round cut in
//!   two there. The end face would run up one and back down the other, which its check refuses
//!   as (partially) coincident edges. The two are folded into one where they are proved to lie
//!   on each other (`fold_doubled_end`, by the heal's
//!   [`fold_face_hairpin`]).
//! - **Failures.** Where upstream returns `SM_ERR` because the face and its neighbours are
//!   not a fillet it removes, or because the removal would continue a face or an edge past
//!   its geometry, the port refuses with a typed cause
//!   ([`crate::error::blend::BlendFailure::RemovalRefused`], classes 130 and 131). A
//!   search or drop that finds nothing or stops, and an argument of its edits that does
//!   not hold, stops it with a named cause
//!   ([`crate::error::blend::BlendFailure::RemovalStopped`]); a call whose status
//!   upstream turns into `SM_ERR` is kept as that stop's cause. Editing not enabled is
//!   [`crate::error::topology::TopologyFailure::EditingDisabled`]. The statuses are
//!   upstream's.
//! - No recursion.

use crate::blend::fillet_exact::{BlendQuadric, QuadricKind};
use crate::curve::curve::p6::DroppedPoint;
use crate::curve::curve::{Curve, CurveKind};
use crate::error::blend::{BlendFailure, RemovalInput, RemovalRefusal as R, RemovalStop};
use crate::error::topology::TopologyFailure;
use crate::error::{
    ignore_status, ignored, EntityRef, Failure, Result, SolidError, SM_ERR_NULL_POINTER,
};
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::geom_utility::p2::ContinuityType;
use crate::geom::global_solver::SolverOperation;
use crate::geom::object::NotifyOperation;
use crate::geom::tol;
use crate::geom::vector2d::{Point2, Vec2};
use crate::heal::coincident_edges::fold_face_hairpin;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3, EFF_ZERO, EFF_ZERO_SQRT};
use crate::nurbs::b_spline_curve_n_lib::TrimMode;
use crate::nurbs::b_spline_surface::p1::SurfParamType;
use crate::nurbs::b_spline_surface::BSplineSurface;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::surface::plane::Plane;
use crate::surface::surface::p3::set_out_of_bounds_enabled;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::brep::p2::{self as brep_p2, NotifyArg};
use crate::topology::brep::p3::{self as brep_p3, with_kernel_callbacks, DeleteFaceOptions};
use crate::topology::brep::p4::{self as brep_p4, DeleteEnv};
use crate::topology::edge::{self, SetCurveOptions};
use crate::topology::edgeuse::p1::{self as eu1, UvTrimCurveArg};
use crate::topology::edgeuse::p3::get_or_create_uv_trim_curve;
use crate::topology::topology_traverser::Marks;
use crate::topology::{vertex, vertexuse, Brep, EdgeId, EdgeuseId, FaceId, LoopuseStart, VertexId};

mod chain;
mod chain_edit;
pub mod ring;
pub(in crate::blend) use chain::{close_tip, Tip};

pub use chain::delete_fillet_faces;

const OP: &str = "blend::fillet_removal";

/// `SM_ERR` where the removal refuses the face, for `reason`: a
/// [`BlendFailure::RemovalRefused`], a refusal no size decides.
#[track_caller]
fn refused(reason: R) -> SolidError {
    SolidError::blend(OP, BlendFailure::RemovalRefused(reason))
}

/// [`refused`], keeping `cause`, the error of the stage the refusal comes from.
#[track_caller]
fn refused_for(reason: R, cause: SolidError) -> SolidError {
    Failure::new(OP, BlendFailure::RemovalRefused(reason))
        .caused_by(cause)
        .into_error()
}

/// The removal stops, for `stop` ([`BlendFailure::RemovalStopped`], with the stop's kind
/// and status).
#[track_caller]
fn stopped(stop: RemovalStop) -> SolidError {
    SolidError::blend(OP, BlendFailure::RemovalStopped(stop))
}

/// Whether `e` is the removal's stop `stop` ([`stopped`]).
fn is_stop(e: &SolidError, stop: RemovalStop) -> bool {
    e.blend_failure() == Some(&BlendFailure::RemovalStopped(stop))
}

/// The removal stops, for `stop`, after a call it made failed with `cause`, which is kept
/// (upstream `SER(SM_ERR)` of the call's status): the cause decides whether it is a defect
/// or a refusal. An unported or cancelled call passes on as it is.
#[track_caller]
fn stopped_after(stop: RemovalStop, cause: SolidError) -> SolidError {
    if cause.is_unported_or_cancelled() {
        return cause;
    }
    Failure::new(OP, BlendFailure::RemovalStopped(stop))
        .caused_by(cause)
        .into_error()
}

/// A failure that is the removal's own fault: `why` names the object the removal holds,
/// has just made or has checked, and why it cannot be missing ([`BlendFailure::Defect`],
/// with the `SM_ERR_NULL_POINTER` status of upstream's `NER`).
#[track_caller]
fn own<T>(v: Option<T>, why: &'static str) -> Result<T> {
    match v {
        Some(v) => Ok(v),
        None => Err(Failure::new(OP, BlendFailure::Defect { why })
            .with_status(SM_ERR_NULL_POINTER)
            .into_error()),
    }
}

/// A failure that is the removal's own fault, with the `SM_ERR` status upstream returns
/// there ([`BlendFailure::Defect`]).
#[track_caller]
fn defect(why: &'static str) -> SolidError {
    SolidError::blend(OP, BlendFailure::Defect { why })
}

/// `NER(p)` of a link of the topology the removal walks: missing, `input` names it
/// ([`BlendFailure::RemovalInputMissing`], `SM_ERR_NULL_POINTER`).
#[track_caller]
fn have<T>(v: Option<T>, input: RemovalInput) -> Result<T> {
    match v {
        Some(v) => Ok(v),
        None => Err(SolidError::blend(
            OP,
            BlendFailure::RemovalInputMissing(input),
        )),
    }
}

/// `NER(pEdge->GetCurve())`: the body's edge `e` has no curve
/// ([`BlendFailure::EdgeWithoutCurve`] at the edge, `SM_ERR_NULL_POINTER`).
#[track_caller]
fn edge_curve(b: &Brep, e: EdgeId) -> Result<&Curve> {
    match edge::curve(b, e)? {
        Some(c) => Ok(c),
        None => Err(no_curve(e)),
    }
}

/// The body's edge `e` has no curve ([`BlendFailure::EdgeWithoutCurve`] at the edge,
/// `SM_ERR_NULL_POINTER`).
#[track_caller]
fn no_curve(e: EdgeId) -> SolidError {
    Failure::new(OP, BlendFailure::EdgeWithoutCurve)
        .with_status(SM_ERR_NULL_POINTER)
        .at(EntityRef::Edge(e))
        .into_error()
}

/// `NER(pFace->GetSurface())`: the body's face `f` has no surface
/// ([`BlendFailure::FaceHasNoSurface`] at the face, `SM_ERR_NULL_POINTER`).
#[track_caller]
fn face_surface(b: &Brep, f: FaceId) -> Result<&Surface> {
    match crate::topology::face::p2::surface(b, f)? {
        Some(s) => Ok(s),
        None => Err(no_surface(f)),
    }
}

/// The body's face `f` has no surface ([`BlendFailure::FaceHasNoSurface`] at the face,
/// `SM_ERR_NULL_POINTER`).
#[track_caller]
fn no_surface(f: FaceId) -> SolidError {
    Failure::new(OP, BlendFailure::FaceHasNoSurface)
        .with_status(SM_ERR_NULL_POINTER)
        .at(EntityRef::Face(f))
        .into_error()
}

/// `NER` of a vertex of the body's edge `edge`: it lacks one at an end
/// ([`BlendFailure::EdgeWithoutVertices`], `SM_ERR_NULL_POINTER`).
#[track_caller]
fn edge_vertex(v: Option<VertexId>, edge: EdgeId) -> Result<VertexId> {
    match v {
        Some(v) => Ok(v),
        None => Err(SolidError::blend(
            OP,
            BlendFailure::EdgeWithoutVertices { edge },
        )),
    }
}

/// `curve` (of the edge `edge`, where there is one) has no B-spline form where upstream
/// casts it to `SmBSplineCurve` and dereferences the result
/// ([`BlendFailure::CurveWithoutNet`], keeping `SM_ERR_NULL_POINTER`; rule 8).
#[track_caller]
fn curve_without_net(edge: Option<EdgeId>, curve: &Curve) -> SolidError {
    Failure::new(
        OP,
        BlendFailure::CurveWithoutNet {
            edge,
            kind: curve.type_string(),
        },
    )
    .with_status(SM_ERR_NULL_POINTER)
    .into_error()
}

/// `m_bEditingEnabled` is off: the caller has not enabled editing
/// ([`TopologyFailure::EditingDisabled`], `SM_ERR`).
#[track_caller]
fn editing_disabled() -> SolidError {
    SolidError::topology(OP, TopologyFailure::EditingDisabled)
}

fn null(what: &'static str) -> SolidError {
    SolidError::invalid_input(OP, what)
}

/// The side curve `side_curve` continued past its end at the corner (its high end when
/// `high_end`) far enough to reach `corner`, its end span continued (the old part keeps its
/// parameters: a line stays the line, a rational arc stays on its circle), and the drop of
/// `corner` onto it.
fn run_on_curve(
    k: &Kernel,
    side_curve: &Curve,
    high_end: bool,
    corner: Point3,
    tol: f64,
) -> Result<(Curve, Result<DroppedPoint>)> {
    let curve_ivl = side_curve.natural_interval();
    let end = if high_end {
        curve_ivl.max()
    } else {
        curve_ivl.min()
    };
    let pv = side_curve.evaluate(k, end, 1, true, false)?;
    let [p0, d1, ..] = pv.as_slice() else {
        return Err(null("short evaluation"));
    };
    let (p0, d1) = (*p0, *d1);
    let speed = d1.length();
    // (`!(dSpeed > SM_EFF_ZERO)`: a NaN speed fails too)
    if speed.is_nan() || speed <= EFF_ZERO {
        return Err(stopped(RemovalStop::RunOnEndHasNoSpeed));
    }
    let side_part = own(
        bspline_part_with_nurb(side_curve)?,
        "the side curve's B-spline part was checked by the caller",
    )?;
    // The chord over the end speed reaches a line's corner at once; an arc's parameter
    // slows as it runs on round its circle, so the reach doubles while the corner drops
    // onto the run-on's very end (it lies farther on), a few times at most.
    let mut reach = (p0.distance(corner) + 10.0 * tol) / speed;
    let mut tries = 0;
    loop {
        let far = if high_end { end + reach } else { end - reach };
        let Some(longer) = side_part.create_extended_curve(far, ContinuityType::CInfinity, true)?
        else {
            return Err(stopped(RemovalStop::CurveNotExtended));
        };
        let longer = Curve::from(longer);
        let drop = longer.drop_point(
            k,
            &longer.natural_interval(),
            corner,
            None,
            tol * 10.0,
            Some(far),
            SolverOperation::Minimize,
        );
        tries += 1;
        let short = matches!(&drop, Ok(d) if d.success && d.distance > tol
            && (d.parameter - far).abs() <= EFF_ZERO_SQRT * (1.0 + far.abs()));
        if !short || tries >= 4 {
            return Ok((longer, drop));
        }
        reach *= 2.0;
    }
}

/// The corner dropped onto the side edge's run-on line (exact only, WR-606): the drop when it
/// converged within `tol`; [`R::CornerOffSideLine`] when it converged farther away; a stop
/// when the drop stopped or failed, which proves nothing about the line (#15034 rule 5; a
/// failed call is kept as the cause). Unported and cancelled calls pass on.
#[track_caller]
fn run_on_drop(drop: Result<DroppedPoint>, tol: f64) -> Result<DroppedPoint> {
    match drop {
        Ok(d) if d.success && d.distance <= tol => Ok(d),
        Err(e) => Err(stopped_after(RemovalStop::RunOnDropFailed, e)),
        Ok(d) if !d.success => Err(stopped(RemovalStop::RunOnDropStopped)),
        Ok(_) => Err(refused(R::CornerOffSideLine)),
    }
}

/// A curved side edge that does not reach the new corner (exact only, WR-606):
/// [`R::SideEdgeNotStraight`] when the drop onto it converged (`decided`), so that it stops
/// short is proved; a stop when the drop stopped or failed (#15034 rule 5), keeping the
/// failed drop's error (`drop_err`) as its cause.
#[track_caller]
fn curved_side_edge(decided: bool, drop_err: Option<SolidError>) -> SolidError {
    if decided {
        refused(R::SideEdgeNotStraight)
    } else if let Some(e) = drop_err {
        stopped_after(RemovalStop::SideEdgeDropFailed, e)
    } else {
        stopped(RemovalStop::SideEdgeDropStopped)
    }
}

/// One corner of the fillet face (`SmFilletCornerInfo`): its vertex, the vertex's UV
/// positions in the fillet, end and tangent faces, the tangent face's UV position of the
/// new corner, and the side edge (the third edge at the vertex) with its extension.
///
/// The side edge's curve extension: when [`FilletCornerInfo::new_side_edge_extension_3d`]
/// is `None`, [`FilletCornerInfo::new_side_edge_param`] is the new corner's parameter on
/// the side edge's curve, which already reaches it.
#[derive(Debug, Clone, Default)]
#[allow(
    clippy::struct_excessive_bools,
    reason = "upstream's independent SmFilletCornerInfo members and the not-upstream side tangency"
)]
pub struct FilletCornerInfo {
    /// `m_pVertex`.
    pub vertex: Option<VertexId>,
    /// `m_sUVFilSurf`.
    pub uv_fil_surf: Point2,
    /// `m_sUVTanSurfOld`.
    pub uv_tan_surf_old: Point2,
    /// `m_sUVEndSurfOld`.
    pub uv_end_surf_old: Point2,
    /// `m_sUVTanSurfNew`.
    pub uv_tan_surf_new: Point2,
    /// `m_pNewSideEdgeExtension3d`.
    pub new_side_edge_extension_3d: Option<Curve>,
    /// `m_pNewSideEdgeExtEndFaceUV`.
    pub new_side_edge_ext_end_face_uv: Option<Curve>,
    /// `m_pNewSideEdgeExtTanFaceUV`.
    pub new_side_edge_ext_tan_face_uv: Option<Curve>,
    /// Not upstream (WR-606, exact only; SolidCraft change, tangency-labs/smlib 5b0534b):
    /// the side edge's line run on to the new corner (`m_pNewSideCurve`), until
    /// `DoRemoval` installs it.
    pub new_side_curve: Option<Curve>,
    /// WR-606 (`m_bSideCurveReplaced`): `DoRemoval` put [`Self::new_side_curve`] on the
    /// side edge.
    pub side_curve_replaced: bool,
    /// WR-606 (`m_bRebuildSideUVs`, exact only): `DoRemoval` makes the side edge's UV
    /// trim curves anew.
    pub rebuild_side_uvs: bool,
    /// `m_pSideEdge`.
    pub side_edge: Option<EdgeId>,
    /// `m_bHighEndOfSideEdge`.
    pub high_end_of_side_edge: bool,
    /// Not upstream: the side edge is a tangent edge, the end face touching the tangent face
    /// along it (a box's side in its cylinder's tangent plane). The new corner at this end is
    /// then found on the side edge's curve (`FilletRemoval::corner_on_touching_side`).
    pub side_edge_tangent: bool,
    /// `m_dNewSideEdgeParam`: the parameter of the srf/srf/srf intersection point on the
    /// side edge's curve.
    pub new_side_edge_param: f64,
    /// Not upstream: the new corner is the side edge's far vertex (an end face whose edge
    /// along the tangent face spans the fillet exactly, such as a flat cap across a round's
    /// end), so no side edge is left: `DoRemoval` squeezes it into the corner's vertex.
    pub side_edge_collapses: bool,
}

impl FilletCornerInfo {
    /// `NoSideEdge`: more than three edges meet at the corner vertex.
    #[must_use]
    pub const fn no_side_edge(&self) -> bool {
        self.side_edge.is_none()
    }
}

/// The removal of one fillet face (`SmFilletRemoval`): the fillet face must have four
/// edges, two opposite ones tangent (the sides) and the other two not (the ends); the
/// surfaces of its four neighbours must be `SmBSplineSurface`s. All intersections are
/// made before the B-rep changes, except that a side edge's UV trim curve that does not
/// reach its new corner is extended (or cleared) on the way, as upstream does.
#[derive(Debug, Clone)]
#[allow(clippy::struct_excessive_bools)] // upstream's independent SmBoolean members
pub struct FilletRemoval {
    /// `m_pFaceToDelete`.
    face_to_delete: FaceId,
    /// `m_d3dTol`.
    tol_3d: f64,
    /// `m_aTanEdges`.
    tan_edges: [Option<EdgeId>; 2],
    /// `m_aTanFaces`.
    tan_faces: [Option<FaceId>; 2],
    /// `m_aEndEdges`.
    end_edges: [Option<EdgeId>; 2],
    /// `m_aEndFaces`.
    end_faces: [Option<FaceId>; 2],
    /// `m_eRailParam`: u or v runs along the fillet.
    rail_param: SurfParamType,
    /// `m_bEndsSwapped`.
    ends_swapped: bool,
    /// `m_bSidesSwapped`.
    sides_swapped: bool,
    /// `m_aNewVtxPts`.
    new_vtx_pts: [Point3; 2],
    /// `m_aNewVtxTols`.
    new_vtx_tols: [f64; 2],
    /// `m_aUVEndSurfNew`.
    uv_end_surf_new: [Point2; 2],
    /// `m_dNewEdgeDeviation`.
    new_edge_deviation: f64,
    /// `m_pNewEdgeCurve3d`.
    new_edge_curve_3d: Option<Curve>,
    /// `m_aNewEdgeCurveUVs`.
    new_edge_curve_uvs: [Option<Curve>; 2],
    /// `m_aCornerInfo[which end][which side]`.
    corners: [[FilletCornerInfo; 2]; 2],
    /// Not upstream (WR-606, `m_bExactOnly`): see [`FilletRemoval::set_exact_only`].
    exact_only: bool,
    /// Not upstream (WR-606, `m_bNotExact`): see [`FilletRemoval::not_exact`].
    not_exact: bool,
    /// Not upstream (tangency-labs/solidcraft#34108): the End of a round built across a
    /// notch ([`SplitEnd`]), where the fillet face has five edges.
    split_end: Option<SplitEnd>,
    /// Not upstream (#34108): see [`FilletRemoval::set_split_ends`].
    split_ends: bool,
}

/// Not upstream (tangency-labs/solidcraft#34108): an end of the fillet face made of two
/// edges on two end faces that meet along a third edge, the notch, at the vertex between
/// them (the End a round builds across a notch,
/// `blend::fillet_corner::topology::nx1_end`'s `notch_split`). The new corner lies on the
/// notch's line: both end faces and both tangent faces pass through it. The two end edges go,
/// their vertex is glued into the corner with the corners' own, and the notch runs to it.
#[derive(Debug, Clone)]
struct SplitEnd {
    /// The end it is (an index of `end_edges`, `end_faces`, `corners`).
    which_end: usize,
    /// The end edge at each side's corner.
    edges: [EdgeId; 2],
    /// The end face across each of them.
    faces: [FaceId; 2],
    /// The vertex between the two end edges.
    vertex: VertexId,
    /// The edge between the two end faces at that vertex.
    notch: EdgeId,
    /// The new corner's UV position on each end face.
    uv_new: [Point2; 2],
}

impl FilletRemoval {
    /// `SmFilletRemoval(pFaceToDelete, d3dTolerance)`.
    #[must_use]
    pub fn new(face_to_delete: FaceId, tol_3d: f64) -> Self {
        Self {
            face_to_delete,
            tol_3d,
            tan_edges: [None; 2],
            tan_faces: [None; 2],
            end_edges: [None; 2],
            end_faces: [None; 2],
            rail_param: SurfParamType::U,
            ends_swapped: false,
            sides_swapped: false,
            new_vtx_pts: [Point3::UNDEF; 2],
            new_vtx_tols: [0.0; 2],
            uv_end_surf_new: [Point2::UNDEF; 2],
            new_edge_deviation: -1.0,
            new_edge_curve_3d: None,
            new_edge_curve_uvs: [None, None],
            corners: Default::default(),
            exact_only: false,
            not_exact: false,
            split_end: None,
            split_ends: true,
        }
    }

    /// Not upstream (WR-606; SolidCraft change, tangency-labs/smlib 5b0534b,
    /// `SetExactOnly`): remove only what SMLib makes exactly. A side edge runs on to
    /// the new corner only along its line (not on a fitted intersection), a face grows
    /// only within its surface's domain or on a plane, and every corner has a side
    /// edge. Otherwise [`FilletRemoval::remove_face`] fails before changing the B-rep,
    /// [`FilletRemoval::not_exact`] true where a continuation was the reason. Off by
    /// default (upstream's removal); [`delete_fillet_face`] never sets it.
    pub fn set_exact_only(&mut self, exact_only: bool) {
        self.exact_only = exact_only;
    }

    /// Not upstream (tangency-labs/solidcraft#34108): whether a round whose End was built across
    /// a notch, a face of five edges, comes off (the default), or is refused as upstream refuses
    /// every face that is not four-sided. For a caller with another way to take it off.
    pub fn set_split_ends(&mut self, split_ends: bool) {
        self.split_ends = split_ends;
    }

    /// Not upstream (WR-606, `NotExact`): an exact-only removal failed because a
    /// continuation would not be exact.
    #[must_use]
    pub const fn not_exact(&self) -> bool {
        self.not_exact
    }

    /// Not upstream (WR-606, `GetSharpEdge`): the edge the fillet became (after a
    /// successful [`FilletRemoval::remove_face`]).
    #[must_use]
    pub const fn sharp_edge(&self) -> Option<EdgeId> {
        self.tan_edges[0]
    }

    /// `RemoveFace`: collects the fillet's topology, intersects the new corners, the side
    /// edges' extensions and the tangent surfaces, then edits the B-rep.
    ///
    /// # Errors
    ///
    /// `SM_ERR` for a face that is not a four-sided fillet between B-spline surfaces or
    /// when an intersection fails (the B-rep is unchanged then, but for side-edge UV trim
    /// curves extended or cleared on the way); those of the edits.
    pub fn remove_face(&mut self, k: &mut Kernel, b: &mut Brep) -> Result<()> {
        // Collect the two tangent edges, two end edges,
        // and the Faces across those edges.
        self.collect_fillet_topology(k, b)?;

        // Not upstream: two planar tangent faces that are parallel (a round of half a turn
        // between two walls, the end of a slot) never meet, so there is no sharp edge to put
        // back; refused as such before the corner solve, which otherwise fails to find a
        // corner that does not exist.
        self.refuse_parallel_supports(k, b)?;

        // For both ends:
        for which_end in 0..2 {
            self.calc_new_corner_vertices(k, b, which_end)?;
            self.split_end_corner(k, b, which_end)?;
            // For both sides at this end:
            for which_side in 0..2 {
                self.find_side_edge_extensions(k, b, which_end, which_side)?;
            }
        }

        // Intersect the surfaces of the tangent Faces (which have been extended).
        self.intersect_tangent_surfaces(k, b)?;

        // Not upstream (WR-606, exact only): a face grows over the fillet's place within
        // its surface's domain, or on a plane (a plane continued is the same plane); any
        // other surface would be continued past its domain, which SMLib does not do
        // exactly.
        if self.exact_only {
            for ii in 0..2 {
                let uv_end_new = *self
                    .uv_end_surf_new
                    .get(ii)
                    .ok_or_else(|| null("end index"))?;
                let mut faces = vec![self.end_face(ii)?, self.tan_face(ii)?];
                let mut uvs = vec![
                    [uv_end_new, uv_end_new],
                    [
                        self.corner(0, ii)?.uv_tan_surf_new,
                        self.corner(1, ii)?.uv_tan_surf_new,
                    ],
                ];
                // (#34108) a split end's second end face grows to the corner too
                if let Some(se) = self.split_at(ii) {
                    faces.push(se.faces[1]);
                    uvs.push([se.uv_new[1], se.uv_new[1]]);
                }
                for (face, face_uvs) in faces.into_iter().zip(uvs) {
                    let srf = face_surface(b, face)?;
                    let domain = srf.natural_uv_domain_with_nurb(k)?;
                    let slack = EFF_ZERO_SQRT * (1.0 + domain.max_dimension());
                    let mut inside = true;
                    for uv in face_uvs {
                        if uv.x < domain.min().x - slack
                            || uv.x > domain.max().x + slack
                            || uv.y < domain.min().y - slack
                            || uv.y > domain.max().y + slack
                        {
                            inside = false;
                        }
                    }
                    if !inside && !srf.is_kind_of(Plane::TYPE)? {
                        self.not_exact = true;
                        return Err(refused(R::FaceGrowsPastDomain));
                    }
                }
            }
        }

        // Ok, we've collected all of the info without incident.
        // Start digging into the Brep.
        self.do_removal(k, b)
    }

    fn corner(&self, which_end: usize, which_side: usize) -> Result<&FilletCornerInfo> {
        self.corners
            .get(which_end)
            .and_then(|c| c.get(which_side))
            .ok_or_else(|| null("corner index"))
    }

    fn corner_mut(&mut self, which_end: usize, which_side: usize) -> Result<&mut FilletCornerInfo> {
        self.corners
            .get_mut(which_end)
            .and_then(|c| c.get_mut(which_side))
            .ok_or_else(|| null("corner index"))
    }

    fn tan_edge(&self, i: usize) -> Result<EdgeId> {
        own(
            self.tan_edges.get(i).copied().flatten(),
            "the tangent edges are found for both indices before any is read",
        )
    }

    fn end_edge(&self, i: usize) -> Result<EdgeId> {
        own(
            self.end_edges.get(i).copied().flatten(),
            "the end edges are found for both indices before any is read",
        )
    }

    fn tan_face(&self, i: usize) -> Result<FaceId> {
        own(
            self.tan_faces.get(i).copied().flatten(),
            "the tangent faces are found for both indices before any is read",
        )
    }

    fn end_face(&self, i: usize) -> Result<FaceId> {
        own(
            self.end_faces.get(i).copied().flatten(),
            "the end faces are found for both indices before any is read",
        )
    }

    /// Not upstream (#34108): the split end at `which_end`, if that end is one.
    fn split_at(&self, which_end: usize) -> Option<&SplitEnd> {
        self.split_end
            .as_ref()
            .filter(|se| se.which_end == which_end)
    }

    /// The end face at the corner of `which_end` and `which_side`: the end's own, or at a
    /// split end the face of that side's end edge.
    fn corner_end_face(&self, which_end: usize, which_side: usize) -> Result<FaceId> {
        match self.split_at(which_end) {
            Some(se) => se
                .faces
                .get(which_side)
                .copied()
                .ok_or_else(|| null("side index")),
            None => self.end_face(which_end),
        }
    }

    /// The end edge at the corner of `which_end` and `which_side` (as
    /// [`Self::corner_end_face`]).
    fn corner_end_edge(&self, which_end: usize, which_side: usize) -> Result<EdgeId> {
        match self.split_at(which_end) {
            Some(se) => se
                .edges
                .get(which_side)
                .copied()
                .ok_or_else(|| null("side index")),
            None => self.end_edge(which_end),
        }
    }

    /// The new corner's UV position on [`Self::corner_end_face`].
    fn corner_uv_end_new(&self, which_end: usize, which_side: usize) -> Result<Point2> {
        match self.split_at(which_end) {
            Some(se) => se
                .uv_new
                .get(which_side)
                .copied()
                .ok_or_else(|| null("side index")),
            None => self
                .uv_end_surf_new
                .get(which_end)
                .copied()
                .ok_or_else(|| null("end index")),
        }
    }

    /// Not upstream (#34108): a five-edged fillet face whose two tangent edges are apart by
    /// one edge on one side and two on the other, the two meeting at a vertex of three edges
    /// whose third lies between their two end faces (an End built across a notch): the
    /// tangent and end edges set, the split end noted, and each corner's vertex. Refused
    /// otherwise, as a face not four-sided.
    fn collect_split_end(&mut self, k: &Kernel, b: &mut Brep, edges: &[EdgeId]) -> Result<()> {
        let mut tangent = Vec::new();
        for &e in edges {
            tangent.push(edge::is_tangent_edge(k, b, e, TANGENCY_TOL_DEG, false)?);
        }
        let at: Vec<usize> = tangent
            .iter()
            .enumerate()
            .filter_map(|(i, &t)| t.then_some(i))
            .collect();
        let [i, j] = at[..] else {
            return Err(refused(R::NotFourEdges));
        };
        let n = edges.len();
        let edge_at = |m: usize| -> Result<EdgeId> {
            // (round the loop once at most: `m` is under twice the edges)
            edges
                .get(m)
                .or_else(|| edges.get(m.checked_sub(n)?))
                .copied()
                .ok_or_else(|| null("fillet face edge index"))
        };
        let (gap0, gap1) = (j - i - 1, n - (j - i) - 1);
        let (split_end, single, pair) = match (gap0, gap1) {
            (1, 2) => (1, edge_at(i + 1)?, [edge_at(j + 1)?, edge_at(j + 2)?]),
            (2, 1) => (0, edge_at(j + 1)?, [edge_at(i + 1)?, edge_at(i + 2)?]),
            _ => return Err(refused(R::NotFourEdges)),
        };
        let (t0, t1) = (edge_at(i)?, edge_at(j)?);
        // the vertex between the pair, and each one's other vertex
        let ends = |e: EdgeId| -> Result<[VertexId; 2]> {
            let verts = edge::vertices(b, e, None)?;
            match verts.as_slice() {
                [Some(v0), Some(v1)] => Ok([*v0, *v1]),
                _ => Err(refused(R::EdgeWithoutTwoVertices)),
            }
        };
        let (p0, p1) = (ends(pair[0])?, ends(pair[1])?);
        let Some(&mid) = p0.iter().find(|v| p1.contains(v)) else {
            return Err(refused(R::NotFourEdges));
        };
        let far = |p: [VertexId; 2]| if p[0] == mid { p[1] } else { p[0] };
        let (far0, far1) = (far(p0), far(p1));
        // each of the pair at the side whose tangent edge it meets
        let (tv0, tv1) = (ends(t0)?, ends(t1)?);
        let side_of = |v: VertexId| -> Option<usize> {
            if tv0.contains(&v) {
                Some(0)
            } else if tv1.contains(&v) {
                Some(1)
            } else {
                None
            }
        };
        let by_side = match (side_of(far0), side_of(far1)) {
            (Some(0), Some(1)) => [(pair[0], far0), (pair[1], far1)],
            (Some(1), Some(0)) => [(pair[1], far1), (pair[0], far0)],
            _ => return Err(refused(R::EndEdgeMissesTangentEdges)),
        };
        let fil_face = self.face_to_delete;
        let across = |b: &Brep, e: EdgeId| -> Result<FaceId> {
            let faces = edge::faces(b, e, None)?;
            match faces.as_slice() {
                [f0, f1] if *f0 == fil_face => Ok(*f1),
                [f0, f1] if *f1 == fil_face => Ok(*f0),
                _ => Err(refused(R::EdgeNotBetweenTwoFaces)),
            }
        };
        let faces = [across(b, by_side[0].0)?, across(b, by_side[1].0)?];
        if faces[0] == faces[1] {
            return Err(refused(R::NotFourEdges));
        }
        // the notch: the third edge at the middle vertex, between the two end faces
        let at_mid = vertex::edges(b, mid, None)?;
        let [_, _, _] = at_mid[..] else {
            return Err(refused(R::NotFourEdges));
        };
        let Some(&notch) = at_mid.iter().find(|e| !pair.contains(e)) else {
            return Err(refused(R::NotFourEdges));
        };
        let mut notch_faces = edge::faces(b, notch, None)?;
        notch_faces.sort_unstable();
        let mut want = faces.to_vec();
        want.sort_unstable();
        if notch_faces != want {
            return Err(refused(R::NotFourEdges));
        }
        self.tan_edges = [Some(t0), Some(t1)];
        let mut end_edges = [Some(single); 2];
        if let Some(slot) = end_edges.get_mut(split_end) {
            *slot = Some(by_side[0].0);
        }
        self.end_edges = end_edges;
        // the single end's corners: its vertex at each tangent edge
        let single_ends = ends(single)?;
        for which_side in 0..2 {
            let tv = if which_side == 0 { tv0 } else { tv1 };
            let Some(&v) = single_ends.iter().find(|v| tv.contains(v)) else {
                return Err(refused(R::EndEdgeMissesTangentEdges));
            };
            self.corner_mut(1 - split_end, which_side)?.vertex = Some(v);
            self.corner_mut(split_end, which_side)?.vertex =
                Some(by_side.get(which_side).ok_or_else(|| null("side index"))?.1);
        }
        self.split_end = Some(SplitEnd {
            which_end: split_end,
            edges: [by_side[0].0, by_side[1].0],
            faces,
            vertex: mid,
            notch,
            uv_new: [Point2::UNDEF; 2],
        });
        Ok(())
    }

    /// `CollectFilletTopology`: the two tangent and two end edges, the faces across
    /// them, the four corner vertices with their UV positions in their three faces and
    /// their side edges, and the fillet surface's orientation to the ends and sides.
    fn collect_fillet_topology(&mut self, k: &Kernel, b: &mut Brep) -> Result<()> {
        // Identify two tangent Edges and two end Edges.

        // Assumption: GetEdges() returns Edges ordered around the Loop.
        let edges = crate::topology::face::p4::edges(b, self.face_to_delete, None, false, None)?;
        // Not upstream (#34108): an End built across a notch, five edges
        if edges.len() == 5 && self.split_ends {
            self.collect_split_end(k, b, &edges)?;
            return self.collect_fillet_faces_and_corners(k, b);
        }
        let [e0, e1, e2, e3] = edges.as_slice() else {
            return Err(refused(R::NotFourEdges));
        };
        let (e0, e1, e2, e3) = (*e0, *e1, *e2, *e3);

        let tangent =
            |b: &mut Brep, e: EdgeId| edge::is_tangent_edge(k, b, e, TANGENCY_TOL_DEG, false);

        if tangent(b, e0)? {
            if tangent(b, e1)? {
                return Err(refused(R::AdjacentEdgesTangent));
            }
            if !tangent(b, e2)? {
                return Err(refused(R::OppositeEdgeNotTangent));
            }
            if tangent(b, e3)? {
                return Err(refused(R::AdjacentEdgesTangent));
            }

            self.tan_edges = [Some(e0), Some(e2)];
            self.end_edges = [Some(e1), Some(e3)];
        } else if tangent(b, e1)? {
            if tangent(b, e0)? {
                return Err(refused(R::AdjacentEdgesTangent));
            }
            if tangent(b, e2)? {
                return Err(refused(R::AdjacentEdgesTangent));
            }
            if !tangent(b, e3)? {
                return Err(refused(R::OppositeEdgeNotTangent));
            }

            self.tan_edges = [Some(e1), Some(e3)];
            self.end_edges = [Some(e0), Some(e2)];
        } else {
            let (sides, ends) = match chamfer_sides(k, b, self.face_to_delete, [e0, e1, e2, e3])? {
                Sides::FirstThird => ([e0, e2], [e1, e3]),
                Sides::SecondFourth => ([e1, e3], [e0, e2]),
            };
            self.tan_edges = sides.map(Some);
            self.end_edges = ends.map(Some);
        }

        // Get the four corner vertices.

        // First collect both verts from all four Edges: eight total,
        // of which there will be four matching pairs.
        let mut end_verts = [[None; 2]; 2];
        let mut tan_verts = [[None; 2]; 2];
        for (i, (tan, end)) in tan_verts.iter_mut().zip(end_verts.iter_mut()).enumerate() {
            let verts = edge::vertices(b, self.tan_edge(i)?, None)?;
            let [v0, v1] = verts.as_slice() else {
                return Err(refused(R::EdgeWithoutTwoVertices));
            };
            *tan = [*v0, *v1];

            let verts = edge::vertices(b, self.end_edge(i)?, None)?;
            let [v0, v1] = verts.as_slice() else {
                return Err(refused(R::EdgeWithoutTwoVertices));
            };
            *end = [*v0, *v1];
        }

        // Now sort these out.
        for (which_end, &[ev0, ev1]) in end_verts.iter().enumerate() {
            for (which_side, &[tv0, tv1]) in tan_verts.iter().enumerate() {
                let found = if ev0 == tv0 || ev0 == tv1 {
                    ev0
                } else if ev1 == tv0 || ev1 == tv1 {
                    ev1
                } else {
                    return Err(refused(R::EndEdgeMissesTangentEdges));
                };
                self.corner_mut(which_end, which_side)?.vertex = found;
            }
        } // end double loop on two ends / two sides.

        self.collect_fillet_faces_and_corners(k, b)
    }

    /// The second half of `CollectFilletTopology`: the faces across the tangent and end
    /// edges, each corner's UV positions and side edge, and the fillet surface's orientation.
    #[allow(clippy::too_many_lines)] // one upstream routine's second half
    fn collect_fillet_faces_and_corners(&mut self, k: &Kernel, b: &mut Brep) -> Result<()> {
        let tangent =
            |b: &mut Brep, e: EdgeId| edge::is_tangent_edge(k, b, e, TANGENCY_TOL_DEG, false);

        // Find the adjacent Faces.
        // Also, all Surfaces have to be SmBSplineSurfaces.
        // because of CreateExtendedSurface().
        let fil_face = self.face_to_delete;
        let is_b_spline = |b: &Brep, f: FaceId| -> Result<bool> {
            match crate::topology::face::p2::surface(b, f)? {
                Some(s) => s.is_kind_of(BSplineSurface::TYPE),
                None => Ok(false),
            }
        };
        let other_face = |faces: &[FaceId]| -> Result<FaceId> {
            let [f0, f1] = faces else {
                return Err(refused(R::EdgeNotBetweenTwoFaces));
            };
            if *f0 == fil_face {
                Ok(*f1)
            } else if *f1 == fil_face {
                Ok(*f0)
            } else {
                // the edge is one of the fillet face's own, so the fillet face borders it
                Err(defect(
                    "an edge of the fillet face does not border the fillet face",
                ))
            }
        };
        for which_end in 0..2 {
            let faces = edge::faces(b, self.tan_edge(which_end)?, None)?;
            let tan_face = other_face(&faces)?;
            if let Some(slot) = self.tan_faces.get_mut(which_end) {
                *slot = Some(tan_face);
            }
            if !is_b_spline(b, tan_face)? {
                return Err(refused(R::TangentFaceNotBSpline));
            }

            let faces = edge::faces(b, self.end_edge(which_end)?, None)?;
            let end_face = other_face(&faces)?;
            if let Some(slot) = self.end_faces.get_mut(which_end) {
                *slot = Some(end_face);
            }
            if !is_b_spline(b, end_face)? {
                return Err(refused(R::EndFaceNotBSpline));
            }
        } // end for loop on two ends of fillet
          // (#34108) a split end's second end face, a B-spline surface as the first
        if let Some(se) = self.split_end.as_ref() {
            if !is_b_spline(b, se.faces[1])? {
                return Err(refused(R::EndFaceNotBSpline));
            }
        }

        // Fill in surface uv info for the vertices.
        // There are four Vertices, each is in three Faces.
        // Also find the side edges: the third edge coming into each corner vertex.
        for which_end in 0..2 {
            for which_side in 0..2 {
                let vtx = own(
                    self.corner(which_end, which_side)?.vertex,
                    "every corner's vertex is set when the edges are sorted",
                )?;
                let end_face = self.corner_end_face(which_end, which_side)?;
                let tan_face = self.tan_face(which_side)?;

                // Fillet Face:
                let vu = have(
                    vertex::vertexuse_of_face(b, vtx, Some(fil_face))?,
                    RemovalInput::VertexUseOnFace,
                )?;
                let uv_fil = vertexuse::compute_uv_point(k, b, vu, true)?;

                // End Face:
                let vu = have(
                    vertex::vertexuse_of_face(b, vtx, Some(end_face))?,
                    RemovalInput::VertexUseOnFace,
                )?;
                let uv_end = vertexuse::compute_uv_point(k, b, vu, true)?;

                // Tangent Face:
                let vu = have(
                    vertex::vertexuse_of_face(b, vtx, Some(tan_face))?,
                    RemovalInput::VertexUseOnFace,
                )?;
                let uv_tan = vertexuse::compute_uv_point(k, b, vu, true)?;

                // Also find the side edges.
                let vertex_edges = vertex::edges(b, vtx, None)?;
                let mut side_edge = None;
                let mut high_end = false;
                let mut side_tangent = false;
                if vertex_edges.len() == 3 {
                    let end_edge = self.corner_end_edge(which_end, which_side)?;
                    let tan_edge = self.tan_edge(which_side)?;
                    for &this_edge in &vertex_edges {
                        if this_edge == end_edge || this_edge == tan_edge {
                            continue;
                        }
                        side_edge = Some(this_edge);
                        break;
                    }
                    let side = have(side_edge, RemovalInput::SideEdge)?;
                    side_tangent = tangent(b, side)?;

                    // We will also want to know which end of the side edge we're at.
                    let side_vtx = edge::start_vertex(b, side)?;
                    if side_vtx == Some(vtx) {
                        high_end = false;
                    } else {
                        let side_vtx = edge::other_vertex(b, side, side_vtx)?;
                        if side_vtx == Some(vtx) {
                            high_end = true;
                        } else {
                            // If this happens it's our own fault.
                            return Err(defect(
                                "a side edge found at a corner vertex has it at neither end",
                            ));
                        }
                    }
                }
                // (more than three edges: we do things differently; see FilletCornerInfo)

                let corner = self.corner_mut(which_end, which_side)?;
                corner.uv_fil_surf = uv_fil;
                corner.uv_end_surf_old = uv_end;
                corner.uv_tan_surf_old = uv_tan;
                corner.side_edge = side_edge;
                corner.high_end_of_side_edge = high_end;
                corner.side_edge_tangent = side_tangent;
            } // end inner loop
        } // end double loop on four corners, filling in surface uv and side-edge info
          // (#34108) a split end's corners each have their side edge: the end edges go and
          // their vertices are glued into the corner
        if let Some(we) = self.split_end.as_ref().map(|se| se.which_end) {
            if self.corner(we, 0)?.no_side_edge() || self.corner(we, 1)?.no_side_edge() {
                return Err(refused(R::NotFourEdges));
            }
        }

        // Now set the orientation of the fillet surface w.r.t. our Ends and Sides:
        // Look at the directions of the vectors between corner uv values.
        let c00 = self.corner(0, 0)?.uv_fil_surf;
        let vec_end_to_end: Vec2 = self.corner(1, 0)?.uv_fil_surf - c00;
        let vec_side_to_side: Vec2 = self.corner(0, 1)?.uv_fil_surf - c00;
        // (Unitize's status is ignored: a zero vector stays as it is)
        let vec_end_to_end = vec_end_to_end.unitize().unwrap_or(vec_end_to_end);
        let vec_side_to_side = vec_side_to_side.unitize().unwrap_or(vec_side_to_side);

        if vec_end_to_end.x.abs() > vec_end_to_end.y.abs() {
            self.rail_param = SurfParamType::U;
            self.ends_swapped = vec_end_to_end.x < 0.0;
            self.sides_swapped = vec_side_to_side.y < 0.0;
        } else {
            self.rail_param = SurfParamType::V;
            self.ends_swapped = vec_end_to_end.y < 0.0;
            self.sides_swapped = vec_side_to_side.x < 0.0;
        }

        Ok(())
    }

    /// Not upstream: [`R::TangentSurfacesDoNotMeet`] where both tangent faces are planes that
    /// are parallel within the removal's tolerance: across the whole body (the diagonal of its
    /// vertices' box) one plane leans off the other by no more than the tolerance. The round
    /// turns half a turn between them and no sharp edge exists. Planes that lean more meet,
    /// however far off, and go on to the corner solve as before.
    fn refuse_parallel_supports(&self, k: &Kernel, b: &Brep) -> Result<()> {
        let tol = self.tol_3d;
        let planes = [
            face_surface(b, self.tan_face(0)?)?.is_planar(k, tol)?,
            face_surface(b, self.tan_face(1)?)?.is_planar(k, tol)?,
        ];
        if !planes.iter().all(|p| p.is_planar) {
            return Ok(());
        }
        let [Ok(n0), Ok(n1)] = planes.map(|p| p.normal.unitize()) else {
            return Ok(());
        };
        let mut lo = Point3::new(f64::INFINITY, f64::INFINITY, f64::INFINITY);
        let mut hi = Point3::new(f64::NEG_INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
        for &v in b.vertex_list() {
            let p = b.vertex(v)?.point;
            lo = Point3::new(lo.x.min(p.x), lo.y.min(p.y), lo.z.min(p.z));
            hi = Point3::new(hi.x.max(p.x), hi.y.max(p.y), hi.z.max(p.z));
        }
        let size = lo.distance(hi);
        if size.is_finite() && n0.cross(n1).length() * size <= tol {
            return Err(refused(R::TangentSurfacesDoNotMeet));
        }
        Ok(())
    }

    /// `CalcNewCornerVertices(lWhichEnd)`: the srf/srf/srf intersection of the end face
    /// with the two tangent faces at `which_end` (the surfaces evaluated out of bounds,
    /// their domains expanded): the new corner, its tolerance and its UV positions.
    ///
    /// Not upstream: where the end face touches one tangent face along their side edge, the
    /// corner is [`FilletRemoval::corner_on_touching_side`]'s instead.
    fn calc_new_corner_vertices(&mut self, k: &Kernel, b: &Brep, which_end: usize) -> Result<()> {
        if let Some(touching) = self.touching_side(which_end)? {
            return self.corner_on_touching_side(k, b, which_end, touching);
        }

        // Find what will be the new ends of the new Edge:
        // on each end, srf/srf/srf intersect the two tangent Faces and the end Face.
        let tan0 = out_of_bounds_copy(b, self.tan_face(0)?)?;
        let tan1 = out_of_bounds_copy(b, self.tan_face(1)?)?;
        let mut tan_dom0 = tan0.natural_uv_domain_with_nurb(k)?;
        let mut tan_dom1 = tan1.natural_uv_domain_with_nurb(k)?;

        let end_surf = out_of_bounds_copy(b, self.end_face(which_end)?)?;
        let mut end_dom = end_surf.natural_uv_domain_with_nurb(k)?;

        // Also expand the domains, for srf/srf/srf intersect.
        tan_dom0.expand_relative(2.0);
        tan_dom1.expand_relative(2.0);
        end_dom.expand_relative(2.0);

        let c0 = self.corner(which_end, 0)?;
        let c1 = self.corner(which_end, 1)?;
        // (#34108) at a split end, the end face is side 0's, and its corner's position on it
        let uv_end: Point2 = if self.split_at(which_end).is_some() {
            c0.uv_end_surf_old
        } else {
            (c0.uv_end_surf_old + c1.uv_end_surf_old) / 2.0
        };
        let uv_tan0 = c0.uv_tan_surf_old;
        let uv_tan1 = c1.uv_tan_surf_old;

        // Not upstream: an end plane with both tangent faces ruled square to it (planes square
        // to it, cylinders about its normal) meets them in lines and circles, and the corner
        // is where those cross: a closed form, decided from the surfaces before any solve. It
        // only ever adds a corner: where the sections do not cross, or the crossing does not
        // drop onto the three surfaces within the tolerance, the general solve below decides,
        // as without it.
        if let Some(section) = EndSection::of(k, &end_surf, [&tan0, &tan1], self.tol_3d)? {
            let near = end_surf.evaluate_point(k, uv_end)?;
            if let Some(point) = section.corner(near, self.tol_3d) {
                let drop =
                    |s: &Surface, domain: &Extent2d, guess: Point2| -> Result<Option<Point2>> {
                        use crate::surface::surface::p4::NoObject;
                        use crate::surface::surface::p5::DropPointOptions;
                        let opts = DropPointOptions {
                            guess_uv: Some(guess),
                            ..DropPointOptions::default()
                        };
                        let dropped = s.drop_point::<NoObject>(k, point, domain, &opts)?;
                        Ok(dropped.success.then_some(dropped.result_uv))
                    };
                if let (Some(e), Some(t0), Some(t1)) = (
                    drop(&end_surf, &end_dom, uv_end)?,
                    drop(&tan0, &tan_dom0, uv_tan0)?,
                    drop(&tan1, &tan_dom1, uv_tan1)?,
                ) {
                    match self.set_new_corner(
                        k,
                        which_end,
                        [(&end_surf, e), (&tan0, t0), (&tan1, t1)],
                    ) {
                        Ok(()) => return Ok(()),
                        // the crossing past the surfaces' domains: the general solve decides
                        Err(err) if is_stop(&err, RemovalStop::CornerSurfacesApart) => {}
                        Err(err) => return Err(err),
                    }
                }
            }
        }

        let sol = match end_surf.local_surface_surface_intersect(
            k, &end_dom, &tan0, &tan_dom0, &tan1, &tan_dom1, uv_end, uv_tan0, uv_tan1,
        ) {
            Ok(Some(sol)) => sol,
            Ok(None) => return Err(stopped(RemovalStop::CornerNotSolved)),
            Err(e) => return Err(stopped_after(RemovalStop::CornerNotSolved, e)),
        };

        self.set_new_corner(
            k,
            which_end,
            [(&end_surf, sol.uv1), (&tan0, sol.uv2), (&tan1, sol.uv3)],
        )
    }

    /// Not upstream (#34108): at a split end, the new corner (found on side 0's end face)
    /// on side 1's end face too, within the removal's tolerance: its UV position there. Both
    /// end faces pass through the notch's line, so it does; a corner off it stops the
    /// removal, the B-rep unchanged.
    fn split_end_corner(&mut self, k: &Kernel, b: &Brep, which_end: usize) -> Result<()> {
        use crate::surface::surface::p4::NoObject;
        use crate::surface::surface::p5::DropPointOptions;
        let Some(se) = self.split_at(which_end) else {
            return Ok(());
        };
        let other = se.faces[1];
        let point = *self
            .new_vtx_pts
            .get(which_end)
            .ok_or_else(|| null("end index"))?;
        let uv0 = *self
            .uv_end_surf_new
            .get(which_end)
            .ok_or_else(|| null("end index"))?;
        let surf = out_of_bounds_copy(b, other)?;
        let mut domain = surf.natural_uv_domain_with_nurb(k)?;
        domain.expand_relative(2.0);
        let opts = DropPointOptions {
            guess_uv: Some(self.corner(which_end, 1)?.uv_end_surf_old),
            ..DropPointOptions::default()
        };
        let dropped = surf.drop_point::<NoObject>(k, point, &domain, &opts)?;
        if !dropped.success {
            return Err(stopped(RemovalStop::CornerNotSolved));
        }
        let on = surf.evaluate_point(k, dropped.result_uv)?;
        if !on.closer_than(self.tol_3d, point) {
            return Err(stopped(RemovalStop::CornerNotSolved));
        }
        if let Some(se) = self.split_end.as_mut() {
            se.uv_new = [uv0, dropped.result_uv];
        }
        Ok(())
    }

    /// Not upstream: the side, if any, where the end face at `which_end` touches the
    /// tangent face along their side edge: one side only (an end touching both tangent faces
    /// leaves no corner between them).
    fn touching_side(&self, which_end: usize) -> Result<Option<usize>> {
        if self.split_at(which_end).is_some() {
            return Ok(None);
        }
        let touching = [
            self.corner(which_end, 0)?.side_edge_tangent,
            self.corner(which_end, 1)?.side_edge_tangent,
        ];
        Ok(match touching {
            [true, false] => Some(0),
            [false, true] => Some(1),
            _ => None,
        })
    }

    /// Not upstream: the new corner at `which_end` where the end face touches the tangent
    /// face of side `touching` along their side edge. The three surfaces meet where two of
    /// them are tangent, so the srf/srf/srf solve's Jacobian is singular at the corner and
    /// Newton's method finds no root there (the tangential case of surface intersection:
    /// Patrikalakis and Maekawa, *Shape Interrogation for Computer Aided Design and
    /// Manufacturing*, 2002, chapter 5). The corner is then where the side
    /// edge's curve, the curve the two touch along, crosses the other tangent surface, a
    /// crossing at an angle that a curve/surface solve finds. The point's UV positions on
    /// the end and touching surfaces are its drops onto them, from the old corner's.
    fn corner_on_touching_side(
        &mut self,
        k: &Kernel,
        b: &Brep,
        which_end: usize,
        touching: usize,
    ) -> Result<()> {
        use crate::surface::surface::p4::NoObject;
        use crate::surface::surface::p5::DropPointOptions;

        let crossed = usize::from(touching == 0);
        let corner = self.corner(which_end, touching)?;
        let side = own(corner.side_edge, "a touching side is one with a side edge")?;
        let (uv_end_old, uv_touching_old) = (corner.uv_end_surf_old, corner.uv_tan_surf_old);
        let span = edge::interval(b, side)?;
        let t_guess = if corner.high_end_of_side_edge {
            span.max()
        } else {
            span.min()
        };
        let uv_crossed_old = self.corner(which_end, crossed)?.uv_tan_surf_old;
        let curve = edge_curve(b, side)?;

        // (each surface evaluated out of bounds over its domain expanded, as for the
        // srf/srf/srf intersection)
        let grown = |f: FaceId| -> Result<(Surface, Extent2d)> {
            let s = out_of_bounds_copy(b, f)?;
            let mut domain = s.natural_uv_domain_with_nurb(k)?;
            domain.expand_relative(2.0);
            Ok((s, domain))
        };
        let (end_surf, end_dom) = grown(self.end_face(which_end)?)?;
        let (touching_surf, touching_dom) = grown(self.tan_face(touching)?)?;
        let (crossed_surf, crossed_dom) = grown(self.tan_face(crossed)?)?;

        let hit = crossed_surf
            .local_curve_intersect(
                k,
                &crossed_dom,
                curve,
                &curve.natural_interval(),
                self.tol_3d,
                uv_crossed_old,
                t_guess,
            )
            .map_err(|e| stopped_after(RemovalStop::CornerNotSolved, e))?
            .ok_or_else(|| stopped(RemovalStop::CornerNotSolved))?;
        let point = curve.evaluate_point(k, hit.t)?;
        let drop = |s: &Surface, domain: &Extent2d, guess: Point2| -> Result<Point2> {
            let opts = DropPointOptions {
                guess_uv: Some(guess),
                ..DropPointOptions::default()
            };
            let dropped = s.drop_point::<NoObject>(k, point, domain, &opts)?;
            if dropped.success {
                Ok(dropped.result_uv)
            } else {
                Err(stopped(RemovalStop::CornerNotSolved))
            }
        };
        let uv_end = drop(&end_surf, &end_dom, uv_end_old)?;
        let uv_touching = drop(&touching_surf, &touching_dom, uv_touching_old)?;

        let (uv_tan0, uv_tan1, tan0, tan1) = if touching == 0 {
            (uv_touching, hit.uv, &touching_surf, &crossed_surf)
        } else {
            (hit.uv, uv_touching, &crossed_surf, &touching_surf)
        };
        self.set_new_corner(
            k,
            which_end,
            [(&end_surf, uv_end), (tan0, uv_tan0), (tan1, uv_tan1)],
        )
    }

    /// The new corner at `which_end` from its UV positions on the end surface and the two
    /// tangent surfaces (in that order): the UV positions kept, and the vertex at the mean
    /// of the three surface points, its tolerance their spread, which must be within the
    /// removal's tolerance.
    fn set_new_corner(
        &mut self,
        k: &Kernel,
        which_end: usize,
        at: [(&Surface, Point2); 3],
    ) -> Result<()> {
        let [(end_surf, uv_end), (tan0, uv_tan0), (tan1, uv_tan1)] = at;
        // Store the new vtx position and the three surface uv's.
        // Surface uv's first.
        if let Some(slot) = self.uv_end_surf_new.get_mut(which_end) {
            *slot = uv_end;
        }
        self.corner_mut(which_end, 0)?.uv_tan_surf_new = uv_tan0;
        self.corner_mut(which_end, 1)?.uv_tan_surf_new = uv_tan1;

        // Evaluate all three surfaces, check 3d distances,
        // and use the average position.
        // (statuses ignored upstream: a failure leaves the default point)
        let point = |s: &Surface, uv: Point2| -> Result<Point3> {
            Ok(ignored(s.evaluate_point(k, uv))?.unwrap_or(Point3::UNDEF))
        };
        let vtx_pt_end = point(end_surf, uv_end)?;
        let vtx_pt_tan0 = point(tan0, uv_tan0)?;
        let vtx_pt_tan1 = point(tan1, uv_tan1)?;

        let dist00 = vtx_pt_end.distance(vtx_pt_tan0);
        let dist01 = vtx_pt_end.distance(vtx_pt_tan1);
        let dist11 = vtx_pt_tan0.distance(vtx_pt_tan1);
        let tol = self.tol_3d;
        if dist00 > tol || dist01 > tol || dist11 > tol {
            return Err(stopped(RemovalStop::CornerSurfacesApart));
        }

        let new_vtx_pt = (vtx_pt_end + vtx_pt_tan0 + vtx_pt_tan1) / 3.0;
        if let Some(slot) = self.new_vtx_pts.get_mut(which_end) {
            *slot = new_vtx_pt;
        }
        if let Some(slot) = self.new_vtx_tols.get_mut(which_end) {
            *slot = max3(dist00, dist01, dist11);
        }

        Ok(())
    }

    /// `FindSideEdgeExtensions(lWhichEnd, lWhichSide)`: whether the side edge's curve
    /// reaches the new corner (then its parameter there, the edge's UV trim curves
    /// extended to it, or cleared where the extension misses it), else the intersection
    /// of the end and tangent faces from the old corner to the new one. A corner with
    /// more than three edges takes the intersection.
    fn find_side_edge_extensions(
        &mut self,
        k: &Kernel,
        b: &mut Brep,
        which_end: usize,
        which_side: usize,
    ) -> Result<()> {
        let tol = self.tol_3d;
        let mut crv_dist = 2.0 * tol;
        let mut crv_param = 0.0;
        let mut success = false;
        let mut stat_ok = false;
        // the side-edge drop's error, kept as the cause of an exact-only stage failure
        let mut drop_err = None;

        let new_vtx_pt = *self
            .new_vtx_pts
            .get(which_end)
            .ok_or_else(|| null("end index"))?;
        let corner = self.corner(which_end, which_side)?;
        let side_edge = corner.side_edge;
        let high_end = corner.high_end_of_side_edge;

        if let Some(side) = side_edge {
            // Not upstream: the new corner at the side edge's other end leaves nothing of it
            // (a drop onto the end of the curve's own range may not converge there). Not for an
            // exact-only removal (Move/Offset Faces, a Fillet's run-out fill): those keep the
            // drop below, so their results stay as they were (#27130).
            let far = edge::other_vertex(b, side, corner.vertex)?;
            let at_far = match far {
                Some(far) => vertex::point(b, far)?.closer_than(tol, new_vtx_pt),
                None => false,
            };
            if !self.exact_only && at_far {
                let corner = self.corner_mut(which_end, which_side)?;
                corner.side_edge_collapses = true;
                corner.new_side_edge_extension_3d = None;
                return Ok(());
            }
            let ivl = edge::interval(b, side)?;
            let crv_guess_param = if high_end { ivl.max() } else { ivl.min() };
            let curve = edge_curve(b, side)?;
            match curve.drop_point(
                k,
                &curve.natural_interval(),
                new_vtx_pt,
                None,
                tol * 10.0,
                Some(crv_guess_param),
                SolverOperation::Minimize,
            ) {
                Ok(d) => {
                    stat_ok = true;
                    success = d.success;
                    crv_param = d.parameter;
                    crv_dist = d.distance;
                }
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Err(e) => drop_err = Some(e),
            }
        }

        // Not upstream (WR-606 in exact-only mode, now in every mode): a side edge too short
        // to reach the new corner runs on along its own geometry where it is a line, a circle
        // or an ellipse (its end span continued: the same line, or for a rational arc the same
        // conic), instead of a fitted intersection, which cannot be joined onto a conic. An
        // ellipse is where a plane leaning along the next round cuts it (a sloping wall across
        // the round of the wall beside it). In exact-only mode an ellipse is refused, as any
        // other curve is, so that what Move and Offset Faces make stays as it was.
        let reached = stat_ok && success && crv_dist <= tol;
        let runs_on = match side_edge {
            Some(side) if !reached => {
                let c = edge_curve(b, side)?;
                bspline_part(c).is_some()
                    && (matches!(c.kind(), CurveKind::Ellipse(e) if !self.exact_only || e.is_circle())
                        || c.is_linear(k, tol, false)?.linear)
            }
            _ => false,
        };
        if (self.exact_only || runs_on) && !reached {
            // a corner of more than three edges keeps its end edge, on a fitted intersection
            let Some(side) = side_edge else {
                return Err(refused(R::CornerNeedsFittedIntersection));
            };
            let side_curve = edge_curve(b, side)?.clone();
            if !runs_on {
                let decided = stat_ok && success;
                // (an undecided drop proves no inexactness)
                self.not_exact = decided;
                return Err(curved_side_edge(decided, drop_err));
            }
            let (longer, drop) = run_on_curve(k, &side_curve, high_end, new_vtx_pt, tol)?;
            self.corner_mut(which_end, which_side)?.new_side_curve = Some(longer);
            let d = run_on_drop(drop, tol)?;
            stat_ok = true;
            success = d.success;
            crv_param = d.parameter;
            crv_dist = d.distance;
        }

        // Not upstream: a circular side edge too short to reach the new corner runs on along
        // its own circle where the corner lies on it (a round's arc on a wall, cut short by
        // the round removed here, whose end face touches the other tangent face). The end
        // and tangent faces' intersection would be a fitted curve that cannot be joined to
        // the arc; the circle itself is exact. Its UV trims are made anew at the end of
        // DoRemoval. A corner off the circle takes the intersection as before.
        if !(self.exact_only || (stat_ok && success && crv_dist <= tol)) {
            if let Some(side) = side_edge {
                let side_curve = edge_curve(b, side)?.clone();
                if bspline_part(&side_curve).is_some()
                    && crate::curve::ellipse::Ellipse::is_nurb_curve_circle(k, &side_curve, None)?
                        .is_some()
                {
                    let (longer, drop) = run_on_curve(k, &side_curve, high_end, new_vtx_pt, tol)?;
                    match drop {
                        Ok(d) if d.success && d.distance <= tol => {
                            let ivl = edge::interval(b, side)?;
                            let (t0, t1) = if high_end {
                                (ivl.min(), d.parameter)
                            } else {
                                (d.parameter, ivl.max())
                            };
                            if !(t0.is_finite() && t1.is_finite() && t0 < t1) {
                                return Err(stopped(RemovalStop::SideEdgeDropStopped));
                            }
                            let corner = self.corner_mut(which_end, which_side)?;
                            corner.new_side_curve = Some(longer);
                            corner.new_side_edge_param = d.parameter;
                            corner.new_side_edge_extension_3d = None;
                            corner.rebuild_side_uvs = true;
                            return Ok(());
                        }
                        Err(e) if e.is_unported_or_cancelled() => return Err(e),
                        _ => {}
                    }
                }
            }
        }

        if stat_ok && success && crv_dist <= tol {
            // Good, the curve is long enough, just update the Edge domain.
            let side = own(
                side_edge,
                "a drop that converged within tolerance was onto the side edge's curve",
            )?;
            let mut side_edge_extent = edge::interval(b, side)?;
            let high_end = self.corner(which_end, which_side)?.high_end_of_side_edge;
            let (t0, t1) = if high_end {
                (side_edge_extent.min(), crv_param)
            } else {
                (crv_param, side_edge_extent.max())
            };
            if !(t0.is_finite() && t1.is_finite() && t0 < t1) {
                return Err(stopped(RemovalStop::SideEdgeDropStopped));
            }
            let shortened = if high_end {
                crv_param < side_edge_extent.max() - EFF_ZERO
            } else {
                crv_param > side_edge_extent.min() + EFF_ZERO
            };
            {
                let corner = self.corner_mut(which_end, which_side)?;
                corner.new_side_edge_param = crv_param;
                // Just to make sure:
                corner.new_side_edge_extension_3d = None;
                // Rebuild both UV trims whenever the side edge shortens (in either exact or
                // non-exact mode) so its pcurves share the shortened interval.
                if shortened {
                    corner.rebuild_side_uvs = true;
                }
            }

            // Not upstream (WR-606, exact only, and any side edge run on along its own
            // geometry): nothing changes before DoRemoval(), which makes this side edge's UV
            // trims anew from its curve once its interval reaches the corner.
            if self.exact_only || self.corner(which_end, which_side)?.new_side_curve.is_some() {
                self.corner_mut(which_end, which_side)?.rebuild_side_uvs = true;
                return Ok(());
            }
            side_edge_extent.set_min_max(t0, t1)?;
            let side_tol = edge::tolerance(b, side)?;
            let uv_end_new = self.corner_uv_end_new(which_end, which_side)?;
            let uv_tan_new = self.corner(which_end, which_side)?.uv_tan_surf_new;

            // Do End-face uv curve first, then Tan-face uv curve. (Upstream keeps the
            // last UV trim curve read across the two faces when the second has no edge
            // use on its face.)
            let mut uv_curve: Option<Curve> = None;
            for (face, target) in [
                (self.corner_end_face(which_end, which_side)?, uv_end_new),
                (self.tan_face(which_side)?, uv_tan_new),
            ] {
                let edgeuse = edge::edgeuse_of_face(b, side, Some(face))?;
                if let Some(eu) = edgeuse {
                    uv_curve = eu1::uv_trim_curve(b, eu)?.0.cloned();
                }
                let Some(curve) = uv_curve.as_ref() else {
                    continue;
                };
                let uv_extent = curve.natural_interval();
                if side_edge_extent.is_contained_by(&uv_extent, EFF_ZERO) {
                    continue;
                }
                let extended = match bspline_part_with_nurb(curve)? {
                    Some(bs) => ignored(bs.create_extended_curve(
                        crv_param,
                        ContinuityType::CInfinity,
                        true,
                    ))?
                    .flatten(),
                    None => None,
                };
                // Check whether it's good enough.
                let Some(extended) = extended else {
                    continue;
                };
                let eu = edgeuse.ok_or_else(|| null("side edge use"))?;
                let uv_eval = ignored(extended.evaluate_point(crv_param))?.unwrap_or(Point3::UNDEF);
                if uv_eval.closer_than(side_tol, Point3::new(target.x, target.y, 0.0)) {
                    // Good enough.  Swap out the uv curve for the extended one.
                    eu1::set_uv_trim_curve(
                        b,
                        eu,
                        UvTrimCurveArg::New(Box::new(Curve::from(extended))),
                        0.0,
                        true,
                        None,
                    )?;
                } else {
                    // At this point, just clear out the uv curve,
                    // it will be re-created sooner or later.
                    eu1::set_uv_trim_curve(b, eu, UvTrimCurveArg::Null, 0.0, true, None)?;
                }
            } // end both faces
        } else {
            // We have to intersect the end part and append to the edge curve.
            let uv_end_new = self.corner_uv_end_new(which_end, which_side)?;
            let corner = self.corner(which_end, which_side)?;
            let surface0_points = [corner.uv_end_surf_old, uv_end_new];
            let surface1_points = [corner.uv_tan_surf_old, corner.uv_tan_surf_new];

            // Definitely want to give it a start direction.
            // Just start-to-end should be fine, it won't curve much
            // over the radius of a fillet.
            let vtx = own(
                corner.vertex,
                "every corner's vertex is set when the edges are sorted",
            )?;
            let start_dir: Vec3 = new_vtx_pt - b.vertex(vtx)?.point;

            let mut end_surf = out_of_bounds_copy(b, self.corner_end_face(which_end, which_side)?)?;
            let mut tan_surf = out_of_bounds_copy(b, self.tan_face(which_side)?)?;
            let mut uv_domain_end = end_surf.natural_uv_domain_with_nurb(k)?;
            let mut uv_domain_tan = tan_surf.natural_uv_domain_with_nurb(k)?;

            // Also expand the domains, for srf/srf/srf intersect.
            uv_domain_end.expand_relative(2.0);
            uv_domain_tan.expand_relative(2.0);

            // Not upstream: traced within the surfaces' own domains first; a trace that stops
            // short of the new corner is made again with planes continued, as for the new
            // edge (a plane imported or extruded at its face's size ends at the old corner).
            // An edge that does not reach its vertex is no edge: refused.
            let reach = 10.0 * tol;
            let mut found = None;
            for continued in [false, true] {
                if continued {
                    continue_plane(&mut end_surf, &uv_domain_end);
                    continue_plane(&mut tan_surf, &uv_domain_tan);
                }
                let int = end_surf
                    .point_based_surface_intersect(
                        k,
                        &uv_domain_end,
                        &tan_surf,
                        &uv_domain_tan,
                        &surface0_points,
                        &surface1_points,
                        [false, false],
                        [Some(start_dir), None],
                        Some(tol),
                        None,
                    )
                    .map_err(|e| stopped_after(RemovalStop::SideExtensionNotFound, e))?;
                let Some(curve) = int.curve_3d.as_ref() else {
                    continue;
                };
                let span = curve.natural_interval();
                let mut reaches = false;
                for t in [span.min(), span.max()] {
                    reaches |= curve.evaluate_point(k, t)?.closer_than(reach, new_vtx_pt);
                }
                if reaches {
                    found = Some(int);
                    break;
                }
            }
            let Some(int) = found else {
                return Err(stopped(RemovalStop::SideExtensionNotFound));
            };
            let Some(int_crv_3d) = int.curve_3d else {
                return Err(stopped(RemovalStop::SideExtensionNotFound));
            };

            // Save the curves in the kit.
            let corner = self.corner_mut(which_end, which_side)?;
            corner.new_side_edge_extension_3d = Some(int_crv_3d);
            corner.new_side_edge_ext_end_face_uv = int.surface1_uv_curve;
            corner.new_side_edge_ext_tan_face_uv = int.surface2_uv_curve;
        } // end else: had to intersect end portion of side edge curve.

        Ok(())
    }

    /// `IntersectTangentSurfaces`: the intersection of the two tangent faces' surfaces
    /// (evaluated out of bounds, their domains expanded) through the new corners, starting
    /// along the fillet surface's rail direction: the new edge's 3D and UV curves.
    fn intersect_tangent_surfaces(&mut self, k: &Kernel, b: &Brep) -> Result<()> {
        // Collect the uv points for point-based surface intersect.
        let surface0_points = [
            self.corner(0, 0)?.uv_tan_surf_new,
            self.corner(1, 0)?.uv_tan_surf_new,
        ];
        let surface1_points = [
            self.corner(0, 1)?.uv_tan_surf_new,
            self.corner(1, 1)?.uv_tan_surf_new,
        ];

        // Get a start direction.
        let uv = self.corner(0, 0)?.uv_fil_surf;
        let fil_surface = face_surface(b, self.face_to_delete)?;
        let (_pt, su, sv) = fil_surface.evaluate_1st_derivatives(k, uv, true, true)?;
        let start_dir = if self.rail_param == SurfParamType::U {
            if self.ends_swapped {
                -su
            } else {
                su
            }
        } else if self.ends_swapped {
            -sv
        } else {
            sv
        };

        let mut tan0 = out_of_bounds_copy(b, self.tan_face(0)?)?;
        let mut tan1 = out_of_bounds_copy(b, self.tan_face(1)?)?;
        let mut uv_domain1 = tan0.natural_uv_domain_with_nurb(k)?;
        let mut uv_domain2 = tan1.natural_uv_domain_with_nurb(k)?;

        // Also expand the domains, for srf/srf/srf intersect.
        uv_domain1.expand_relative(2.0);
        uv_domain2.expand_relative(2.0);
        // Not upstream: planes continued over them, so the trace reaches the new corners
        // past the faces' edges (WR-606 did this in exact-only mode alone; every removal
        // needs it: a plane imported at its face's size stopped the trace at the old
        // corner, a curve of no length, and the new edge failed its check).
        continue_plane(&mut tan0, &uv_domain1);
        continue_plane(&mut tan1, &uv_domain2);

        let int = tan0
            .point_based_surface_intersect(
                k,
                &uv_domain1,
                &tan1,
                &uv_domain2,
                &surface0_points,
                &surface1_points,
                [false, false],
                [Some(start_dir), None],
                Some(self.tol_3d),
                None,
            )
            .map_err(|e| stopped_after(RemovalStop::TangentIntersectionNotFound, e))?;
        let Some(int_crv_3d) = int.curve_3d else {
            return Err(stopped(RemovalStop::TangentIntersectionNotFound));
        };

        self.new_edge_curve_3d = Some(int_crv_3d);
        self.new_edge_curve_uvs = [int.surface1_uv_curve, int.surface2_uv_curve];
        self.new_edge_deviation = int.deviation.unwrap_or(0.0);

        Ok(())
    }

    /// `DoRemoval`: the topology edit. An end edge at a corner of more than three edges
    /// moves to the tangent face and takes the end/tangent intersection as its geometry;
    /// the fillet face is deleted; the end and tangent faces' domains and surfaces grow
    /// to the new corners; the corner vertices move there and the side edges are
    /// extended to them; the tangent edges take the tangent faces' intersection and are
    /// glued into the new edge, the end edges deleted and the corner vertices glued.
    fn do_removal(&mut self, k: &mut Kernel, b: &mut Brep) -> Result<()> {
        with_kernel_callbacks(k, b, |_k, b, env| {
            let this = Some(NotifyArg::Object(brep_p2::brep_ref(b)));
            brep_p2::notify(b, env, None, NotifyOperation::PreEdit, [this, None, None])
        })?;

        // Before we can delete the Fillet Face, we have to check a complication.
        // If any corner had more than three Edges incident on the vertex,
        // then that End Edge will not be deleted,
        // it must be moved from the Fillet Face to the Tangent Face on the
        // side of the corner in question.
        for which_end in 0..2 {
            let no_side = [
                self.corner(which_end, 0)?.no_side_edge(),
                self.corner(which_end, 1)?.no_side_edge(),
            ];
            if !(no_side[0] || no_side[1]) {
                continue;
            }
            // Here we keep the edge, but it needs to be changed.
            // It was the edge between the Fillet Face and the End Face,
            // and it will now be between the Tangent Face and the End Face.
            let which_side = usize::from(!no_side[0]);
            let end_edge = self.end_edge(which_end)?;
            let corner_vertex = own(
                self.corner(which_end, which_side)?.vertex,
                "every corner's vertex is set when the edges are sorted",
            )?;
            // (status ignored upstream)
            ignore_status(move_vtx_and_edge_to_adjacent_face(
                b,
                corner_vertex,
                end_edge,
                self.face_to_delete,
            ))?;
            // (not upstream: the port's cached topology fields follow the relinked uses)
            b.refresh_cached_topology();

            // Now change its geometry.
            let old_ivl = edge::interval(b, end_edge)?;
            let old_tan = curve_tangent(k, edge_curve(b, end_edge)?, old_ivl.evaluate(0.5), false)?;
            let corner = self.corner_mut(which_end, which_side)?;
            let new_crv = own(
                corner.new_side_edge_extension_3d.as_mut(),
                "the side extension is made for the corner with a side edge before the end edge is moved",
            )?;
            let new_tan =
                curve_tangent(k, new_crv, new_crv.natural_interval().evaluate(0.5), false)?;
            // Check whether the new geometry goes in the right direction.
            if old_tan.dot(new_tan) < 0.0 {
                let dummy = Extent1d::from_min_max(0.0, 1.0);
                // (statuses ignored upstream)
                ignore_status(new_crv.reverse_parameterization(k, &dummy))?;
                if let Some(c) = corner.new_side_edge_ext_end_face_uv.as_mut() {
                    ignore_status(c.reverse_parameterization(k, &dummy))?;
                }
                if let Some(c) = corner.new_side_edge_ext_tan_face_uv.as_mut() {
                    ignore_status(c.reverse_parameterization(k, &dummy))?;
                }
            }
            let new_crv = own(
                corner.new_side_edge_extension_3d.take(),
                "the side extension is made for the corner with a side edge before the end edge is moved",
            )?;
            let end_uv = corner.new_side_edge_ext_end_face_uv.take();
            let tan_uv = corner.new_side_edge_ext_tan_face_uv.take();

            // Set m_aEndEdges->Curve (deletes the edge's curve and UV trim curves)
            with_kernel_callbacks(k, b, |_k, b, env| {
                edge::replace_3d_curve(b, end_edge, Some(new_crv), env)
            })?;
            own_edge_curve(b, end_edge)?;
            // Set Edgeuse->UVTrimCurve for the edge uses into the end and tangent faces
            // (no validation: they are in an inconsistent state)
            let deviation = self.new_edge_deviation;
            set_trim_curve(
                k,
                b,
                end_edge,
                self.end_face(which_end)?,
                end_uv,
                deviation,
                false,
            )?;
            set_trim_curve(
                k,
                b,
                end_edge,
                self.tan_face(which_side)?,
                tan_uv,
                deviation,
                false,
            )?;
        } // end no-side-edge checks, both ends

        // Now we can delete the fillet Face.
        // Two FALSE flags:
        //  don't delete Edges, etc.;
        //  and don't combine shells/regions.
        let face_to_delete = self.face_to_delete;
        // (status ignored upstream)
        ignore_status(with_kernel_callbacks(k, b, |k, b, env| {
            brep_p3::delete_face(
                k,
                b,
                env,
                &mut Marks::default(),
                face_to_delete,
                DeleteFaceOptions {
                    delete_edges_vertices: false,
                    do_region_nesting: false,
                    region_to_keep: None,
                },
            )
        }))?;

        // Loop over both End faces and Side (tangent) faces,
        // extending them and their surfaces to include any new uv points.
        for i in 0..2 {
            // Update the end faces.
            let face = self.end_face(i)?;
            let mut face_domain = crate::topology::face::p2::uv_domain(b, face)?;
            face_domain.add_point(
                *self
                    .uv_end_surf_new
                    .get(i)
                    .ok_or_else(|| null("end index"))?,
            );
            grow_face(k, b, face, &face_domain)?;
            // (#34108) a split end's second end face
            if let Some((face, uv)) = self.split_at(i).map(|se| (se.faces[1], se.uv_new[1])) {
                let mut face_domain = crate::topology::face::p2::uv_domain(b, face)?;
                face_domain.add_point(uv);
                grow_face(k, b, face, &face_domain)?;
            }

            // Now do the side (tangent) faces.  These have two new uv points.
            let face = self.tan_face(i)?;
            let mut face_domain = crate::topology::face::p2::uv_domain(b, face)?;
            face_domain.add_point(self.corner(0, i)?.uv_tan_surf_new);
            face_domain.add_point(self.corner(1, i)?.uv_tan_surf_new);
            grow_face(k, b, face, &face_domain)?;
        } // end loop on two End faces and two Tangent faces.

        // Now, for both ends:
        //   Set the new vertex positions,
        //   and extend the two side edges.
        for which_end in 0..2 {
            // Set the vertex positions,
            // and adjust their tolerances (only if bigger: TRUE arg).
            let new_vtx_pt = *self
                .new_vtx_pts
                .get(which_end)
                .ok_or_else(|| null("end index"))?;
            let new_tol = *self
                .new_vtx_tols
                .get(which_end)
                .ok_or_else(|| null("end index"))?;

            // But leave the corner alone if we didn't record a side edge
            // (more than three vertices at that vertex).
            for which_side in 0..2 {
                let corner = self.corner(which_end, which_side)?;
                if corner.no_side_edge() {
                    continue;
                }
                let v = own(
                    corner.vertex,
                    "every corner's vertex is set when the edges are sorted",
                )?;
                set_vertex_point(k, b, v, new_vtx_pt)?;
                let zone = tol::zone_tol3d(k, new_tol);
                vertex::set_tolerance(b, v, zone, true, true)?;
            }
            // (#34108) a split end's middle vertex to the corner too, the notch run to it
            if let Some((mid, notch)) = self.split_at(which_end).map(|se| (se.vertex, se.notch)) {
                set_vertex_point(k, b, mid, new_vtx_pt)?;
                let zone = tol::zone_tol3d(k, new_tol);
                vertex::set_tolerance(b, mid, zone, true, true)?;
                self.notch_to_corner(k, b, notch, mid, new_vtx_pt)?;
            }

            // For the side edges: append the last bit of intersection if necessary.
            for which_side in 0..2 {
                if self.corner(which_end, which_side)?.no_side_edge() {
                    continue; // more than three edges, don't extend anything.
                }
                self.extend_side_edge(k, b, which_end, which_side)?;
            } // end loop on two Sides at this end, updating side edges.
        } // end loop on both Ends.

        self.install_new_edge(k, b)
    }

    /// Not upstream (#34108): the notch edge's end at the split end's middle vertex `mid`
    /// moved along its curve to the new corner `point` (its interval's end there set to the
    /// corner's parameter; the corner lies on the notch's line, past `mid`, within its curve).
    fn notch_to_corner(
        &self,
        k: &Kernel,
        b: &mut Brep,
        notch: EdgeId,
        mid: VertexId,
        point: Point3,
    ) -> Result<()> {
        let curve = edge_curve(b, notch)?;
        let along = curve.natural_interval();
        let dropped = curve.drop_point(
            k,
            &along,
            point,
            None,
            self.tol_3d,
            None,
            SolverOperation::Minimize,
        )?;
        if !dropped.success || dropped.distance > self.tol_3d {
            return Err(stopped(RemovalStop::CornerNotSolved));
        }
        let t = dropped.parameter;
        let mut ivl = edge::interval(b, notch)?;
        let at_start = edge::start_vertex(b, notch)? == Some(mid);
        let (t0, t1) = if at_start {
            (t, ivl.max())
        } else {
            (ivl.min(), t)
        };
        if !(t0.is_finite() && t1.is_finite() && t0 < t1) {
            return Err(stopped(RemovalStop::CornerNotSolved));
        }
        ivl.set_min_max(t0, t1)?;
        edge::set_interval(b, notch, &ivl)
    }

    /// The side edge part of `DoRemoval` at one corner: the edge's domain grows to the
    /// new corner's parameter, or the intersection piece is joined onto its curve and UV
    /// trim curves and its domain reset to the far vertex's drop and the joined end.
    fn extend_side_edge(
        &mut self,
        k: &mut Kernel,
        b: &mut Brep,
        which_end: usize,
        which_side: usize,
    ) -> Result<()> {
        let tol = self.tol_3d;
        let end_face = self.corner_end_face(which_end, which_side)?;
        let tan_face = self.tan_face(which_side)?;
        let corner = self.corner(which_end, which_side)?;
        let side_edge = own(
            corner.side_edge,
            "the side edges are extended only at corners that have one",
        )?;
        if corner.side_edge_collapses {
            // The corner's vertex is at the new corner already, where the far one is.
            let survivor = own(
                corner.vertex,
                "every corner's vertex is set when the edges are sorted",
            )?;
            return with_kernel_callbacks(k, b, |k, b, env| {
                crate::topology::brep::p3::squeeze_edge(k, b, env, side_edge, survivor)
            });
        }
        let high_end = corner.high_end_of_side_edge;
        let mut new_side_edge_domain = edge::interval(b, side_edge)?;

        if corner.new_side_edge_extension_3d.is_none() {
            let new_side_edge_param = corner.new_side_edge_param;
            // Not upstream (WR-606, exact only): its line run on to the corner (the old
            // part keeps its parameters); the UV trims go with the old curve and are made
            // anew at the end of DoRemoval.
            if let Some(mut new_curve) = self
                .corner_mut(which_end, which_side)?
                .new_side_curve
                .take()
            {
                with_kernel_callbacks(k, b, |_k, b, env| {
                    let owner = (env.key_of)(EntityRef::Edge(side_edge));
                    let _ = new_curve.set_owner(Some(owner), Some(brep_p2::brep_ref(b)));
                    let options = SetCurveOptions {
                        delete_old_curve: true,
                        ..SetCurveOptions::default()
                    };
                    edge::set_curve(b, side_edge, Some(new_curve), options, env, [None, None])
                        .map(drop)
                })?;
                self.corner_mut(which_end, which_side)?.side_curve_replaced = true;
            }

            // Curve was long enough: move this end of the Edge's domain to the new corner
            // (growing when the side edge extends, shrinking when an oblique end face
            // shortens it back to the sharp corner). Reject collapsed or reversed intervals.
            let (t0, t1) = if high_end {
                (new_side_edge_domain.min(), new_side_edge_param)
            } else {
                (new_side_edge_param, new_side_edge_domain.max())
            };
            if !(t0.is_finite() && t1.is_finite() && t0 < t1) {
                return Err(stopped(RemovalStop::SideEdgeDropStopped));
            }
            new_side_edge_domain.set_min_max(t0, t1)?;
            edge::set_interval(b, side_edge, &new_side_edge_domain)?;

            // And the two uv curves: in End face, and Tangent face. (Upstream reads the
            // end face's, making it when missing, and does nothing with it.)
            ignore_status(edge::uv_trim_curve_of_surface(
                k,
                b,
                side_edge,
                Some(end_face),
            ))?;
            return Ok(());
        }

        // Append this curve piece to the side edge's curve.
        // First, we had better make sure that the side edge curve
        // doesn't extend past the original vertex position.
        let Some(mut curve) = b.edge_mut(side_edge)?.curve.take() else {
            return Err(no_curve(side_edge));
        };
        let r = (|| -> Result<Extent1d> {
            // pCurve will have to be a SmBSplineCurve, for JoinWith().
            if bspline_part(&curve).is_none() {
                return Err(curve_without_net(Some(side_edge), &curve));
            }
            let mut curve_domain = curve.natural_interval();
            if high_end {
                curve_domain.set_min_max(curve_domain.min(), new_side_edge_domain.max())?;
            } else {
                curve_domain.set_min_max(new_side_edge_domain.min(), curve_domain.max())?;
            }
            // may snap the interval by tol to existing knots (status ignored)
            ignore_status(curve.trim(k, &mut curve_domain, TrimMode::Notify))?;

            // Now append the new intersection curve.
            let corner = self.corner_mut(which_end, which_side)?;
            let mut ext = own(
                corner.new_side_edge_extension_3d.take(),
                "the extension was checked to be there above",
            )?;
            crate::blend::fillet_corner::p3::join_with(k, &mut curve, high_end, &mut ext, false)?;
            Ok(curve.natural_interval())
        })();
        b.edge_mut(side_edge)?.curve = Some(curve);
        let curve_domain = r?;

        // Find the SideEdge's new domain, and update the Edge.
        // Notes: JoinWith() can completely change the parameterization,
        // and, the far end of the Edge (the vertex) is not necessarily
        // at the end of the curve.
        // So: Update the Edge's domain:
        //   This end: same as this end of curve.
        //   Far end: have to drop the far vertex to the curve.
        // (this end's parameter, the far vertex's point and the guess for its drop)
        let (fixed, far_point, guess) = if high_end {
            let t1 = curve_domain.max();
            // Set t0 at the far end.
            let start = edge_vertex(edge::start_vertex(b, side_edge)?, side_edge)?;
            let far_point = b.vertex(start)?.point;
            (
                t1,
                far_point,
                curve_domain.clamp_value(new_side_edge_domain.min()),
            )
        } else {
            let t0 = curve_domain.min();
            // Set t1 at the far end.
            let near = edge::start_vertex(b, side_edge)?;
            let far = edge_vertex(edge::other_vertex(b, side_edge, near)?, side_edge)?;
            let far_point = b.vertex(far)?.point;
            (
                t0,
                far_point,
                curve_domain.clamp_value(new_side_edge_domain.max()),
            )
        };
        let curve = own(
            edge::curve(b, side_edge)?,
            "the side edge's joined curve was put back just above",
        )?;
        let drop = curve
            .drop_point(
                k,
                &curve_domain,
                far_point,
                None,
                tol,
                Some(guess),
                SolverOperation::Minimize,
            )
            .map_err(|e| stopped_after(RemovalStop::FarVertexDropFailed, e))?;
        if !drop.success {
            return Err(stopped(RemovalStop::FarVertexDropStopped));
        }
        if drop.distance > tol {
            return Err(stopped(RemovalStop::FarVertexOffSideEdge));
        }
        let (t0, t1) = if high_end {
            (drop.parameter, fixed)
        } else {
            (fixed, drop.parameter)
        };

        new_side_edge_domain.set_min_max(t0, t1)?;
        edge::set_interval(b, side_edge, &new_side_edge_domain)?;

        // ... and then we have to do the uv curves also.
        // These domains should be the same as the curve.
        for (face, at_end_face) in [(end_face, true), (tan_face, false)] {
            let corner = self.corner_mut(which_end, which_side)?;
            let slot = if at_end_face {
                &mut corner.new_side_edge_ext_end_face_uv
            } else {
                &mut corner.new_side_edge_ext_tan_face_uv
            };
            let Some(ext_uv) = slot.as_mut() else {
                continue;
            };
            // This gets the same-oriented EU in the Face:
            let Some(side_eu) = edge::edgeuse_of_face(b, side_edge, Some(face))? else {
                continue;
            };
            let Some(holder) = uv_trim_holder(b, side_eu)? else {
                continue;
            };
            let mut side_uv = own(
                b.edgeuse_mut(holder)?.uv_trim_curve.take(),
                "the UV trim holder is an edge use that has a UV trim curve",
            )?;
            let joined = crate::blend::fillet_corner::p3::join_with(
                k,
                &mut side_uv,
                high_end,
                ext_uv,
                false,
            );
            if joined.is_ok() {
                // (status ignored upstream)
                ignore_status(side_uv.edit_parameterization(k, &curve_domain))?;
            }
            b.edgeuse_mut(holder)?.uv_trim_curve = Some(side_uv);
            joined?;
            // Done with this:
            *slot = None;
        }

        Ok(())
    }

    /// The tail of `DoRemoval`: the tangent faces' intersection becomes the surviving
    /// tangent edge's curve (turned to run with it), the end edges are deleted and the
    /// corner vertices glued (at an end without a corner of more than three edges), the
    /// two tangent edges glued, and the new UV trim curves set (the last one validating
    /// the edge's geometry).
    fn install_new_edge(&mut self, k: &mut Kernel, b: &mut Brep) -> Result<()> {
        // Install the intersection curve of the two tangent faces
        // into the two tangent edges -- they will be glued.
        // First check the relative orientation of the two tangent edges: needed for Glue.
        let tan_edge0 = self.tan_edge(0)?;
        let tan_edge1 = self.tan_edge(1)?;
        let domain0 = edge::interval(b, tan_edge0)?;
        let domain1 = edge::interval(b, tan_edge1)?;
        let pv0 = curve_tangent(k, edge_curve(b, tan_edge0)?, domain0.evaluate(0.5), true)?;
        let pv1 = curve_tangent(k, edge_curve(b, tan_edge1)?, domain1.evaluate(0.5), true)?;
        let orient = if pv0.dot(pv1) > 0.0 {
            OrientType::Same
        } else {
            OrientType::Opposite
        };

        // Note, don't install the new curve in both edges.
        // One edge will be deleted, which deletes its curve.
        let survive_edge = tan_edge0;
        let delete_edge = tan_edge1;

        // We have to get the direction of the new Edge curve right:
        // it has to run in the same direction as the Edge.
        let mut new_curve = own(
            self.new_edge_curve_3d.take(),
            "the tangent faces' intersection is made before the new edge is installed",
        )?;
        let new_domain = new_curve.natural_interval();
        let new_tan = curve_tangent(k, &new_curve, new_domain.evaluate(0.5), true)?;
        if pv0.dot(new_tan) < 0.0 {
            // (statuses ignored upstream)
            ignore_status(new_curve.reverse_parameterization(k, &new_domain))?;
            for uv in self.new_edge_curve_uvs.iter_mut().flatten() {
                let domain = uv.natural_interval();
                ignore_status(uv.reverse_parameterization(k, &domain))?;
            }
        }
        let domain0 = new_curve.natural_interval();

        // TRUE = delete the edge's curve (and its UV trim curves)
        with_kernel_callbacks(k, b, |_k, b, env| {
            let options = SetCurveOptions {
                delete_old_curve: true,
                ..SetCurveOptions::default()
            };
            edge::set_curve(b, survive_edge, Some(new_curve), options, env, [None, None])?;
            own_edge_curve(b, survive_edge)?;
            edge::set_curve(b, delete_edge, None, options, env, [None, None])?;
            Ok(())
        })?;

        // and update the Edges' intervals.
        // Would be just the domain of the new int curve: it went vertex-to-vertex.
        edge::set_interval(b, survive_edge, &domain0)?;
        edge::set_interval(b, delete_edge, &domain0)?;

        // Now we can delete the two end Edges, and glue the vertices,
        // unless either vertex at either end has more than three vertices
        // (in which case we didn't record a side edge).
        for which_end in 0..2 {
            let c0 = self.corner(which_end, 0)?;
            let c1 = self.corner(which_end, 1)?;
            if c0.no_side_edge() || c1.no_side_edge() {
                continue;
            }
            let (v0, v1) = (c0.vertex, c1.vertex);
            // (#34108) a split end: both its end edges go, and its middle vertex is glued
            // into the corner with the corners' own
            if let Some((edges, mid)) = self.split_at(which_end).map(|se| (se.edges, se.vertex)) {
                for end_edge in edges {
                    with_kernel_callbacks(k, b, |k, b, env| {
                        brep_p4::delete_edge(k, b, &mut DeleteEnv::from_notify(env), end_edge, None)
                    })?;
                }
                crate::topology::brep::p5::glue_vertices(k, b, v0, v1, None)?;
                crate::topology::brep::p5::glue_vertices(k, b, v0, Some(mid), None)?;
                continue;
            }
            let end_edge = self.end_edge(which_end)?;
            with_kernel_callbacks(k, b, |k, b, env| {
                brep_p4::delete_edge(k, b, &mut DeleteEnv::from_notify(env), end_edge, None)
            })?;
            crate::topology::brep::p5::glue_vertices(k, b, v0, v1, None)?;
        }

        // Now glue the two tangent edges, which will become the new (non-tangent) Edge.
        with_kernel_callbacks(k, b, |k, b, env| {
            glue_edges(k, b, env, survive_edge, orient, 0.0, delete_edge)
        })?;

        // Set Edgeuse->UVTrimCurve for the edge uses into the tangent faces
        // (the last one validating the geometry)
        let [uv0, uv1] = std::mem::take(&mut self.new_edge_curve_uvs);
        let deviation = self.new_edge_deviation;
        set_trim_curve(k, b, survive_edge, self.tan_face(0)?, uv0, deviation, false)?;
        set_trim_curve(k, b, survive_edge, self.tan_face(1)?, uv1, deviation, true)?;

        // Not upstream (WR-606, exact only): UV trims of the side edges that run on to the
        // corners, made anew.
        for which_end in 0..2 {
            for which_side in 0..2 {
                let corner = self.corner(which_end, which_side)?;
                let Some(side) = corner.side_edge else {
                    continue;
                };
                if corner.side_edge_collapses {
                    continue; // squeezed away
                }
                if !(corner.side_curve_replaced || corner.rebuild_side_uvs) {
                    continue;
                }
                let uses = b.edge(side)?.edgeuses.clone();
                for &eu in &uses {
                    // (status ignored)
                    ignore_status(eu1::delete_uv_trim_curve(b, eu))?;
                }
                for &eu in &uses {
                    get_or_create_uv_trim_curve(k, b, eu, false, false, true)?.status?;
                    if eu1::uv_trim_curve(b, eu)?.0.is_none() {
                        return Err(Failure::new(
                            OP,
                            BlendFailure::RemovalStopped(RemovalStop::UvTrimNotMade),
                        )
                        .at(EntityRef::Edgeuse(eu))
                        .into_error());
                    }
                }
            }
        }

        // Not upstream (#34108): the notch run to a split end's corner, its UV trims made
        // anew from its curve
        if let Some(notch) = self.split_end.as_ref().map(|se| se.notch) {
            let uses = b.edge(notch)?.edgeuses.clone();
            for &eu in &uses {
                // (status ignored)
                ignore_status(eu1::delete_uv_trim_curve(b, eu))?;
            }
            for &eu in &uses {
                get_or_create_uv_trim_curve(k, b, eu, false, false, true)?.status?;
                if eu1::uv_trim_curve(b, eu)?.0.is_none() {
                    return Err(Failure::new(
                        OP,
                        BlendFailure::RemovalStopped(RemovalStop::UvTrimNotMade),
                    )
                    .at(EntityRef::Edgeuse(eu))
                    .into_error());
                }
            }
        }

        // Not upstream: an end whose one side edge was squeezed away and whose other corner
        // kept the end edge (more than three edges there) can leave the end face between that
        // end edge, now along the tangent face, and an edge of the end face it lies on (a cap
        // across the round's end, as wide as the round): a face of no area, which goes, its
        // two edges glued into one.
        for which_end in 0..2 {
            let c0 = self.corner(which_end, 0)?;
            let c1 = self.corner(which_end, 1)?;
            let one_squeezed = (c0.side_edge_collapses && c1.no_side_edge())
                || (c1.side_edge_collapses && c0.no_side_edge());
            if !one_squeezed {
                continue;
            }
            let end_face = self.end_face(which_end)?;
            let end_edge = self.end_edge(which_end)?;
            if let Some(other) = coincident_partner(k, b, end_face, end_edge, self.tol_3d)? {
                remove_sliver(k, b, end_face, other, end_edge)?;
            }
        }

        // Not upstream: the kept end edge, now along the tangent face, can lie on the end face's
        // next edge at the corner of more than three edges (the end of a wall that stands on the
        // edge of a plate: the round's end cut the wall's upright edge there in two).
        for which_end in 0..2 {
            let kept = match [self.corner(which_end, 0)?, self.corner(which_end, 1)?] {
                [c0, c1] if c0.no_side_edge() && !c1.no_side_edge() => c0.vertex,
                [c0, c1] if c1.no_side_edge() && !c0.no_side_edge() => c1.vertex,
                _ => continue,
            };
            let end_face = self.end_face(which_end)?;
            let end_edge = self.end_edge(which_end)?;
            let Some(tip) = kept else {
                continue;
            };
            // (the cap above may have gone with its edge)
            if b.face(end_face).is_ok() && b.edge(end_edge).is_ok() {
                fold_doubled_end(k, b, end_face, end_edge, tip)?;
            }
        }

        // And that should do it.
        Ok(())
    }
}

/// Not upstream: takes out the stretch along which the loop of the end face `f` runs up to `tip`
/// on one edge and back on another, `end_edge` one of the two: the faces across them then meet
/// at one edge, and `f` ends at the sharp corner. The vertex `tip` goes too where only the two
/// pieces of one edge are left at it. The B-rep stays as it is where the two edges are not
/// proved to lie on each other.
fn fold_doubled_end(
    k: &mut Kernel,
    b: &mut Brep,
    f: FaceId,
    end_edge: EdgeId,
    tip: VertexId,
) -> Result<()> {
    let mut beside = Vec::new();
    for e in vertex::edges(b, tip, None)? {
        if e != end_edge && edge::faces(b, e, None)?.contains(&f) {
            beside.push(e);
        }
    }
    let [other] = beside[..] else {
        return Ok(());
    };
    let (Some(corner), Some(far)) = (
        edge::other_vertex(b, end_edge, Some(tip))?,
        edge::other_vertex(b, other, Some(tip))?,
    ) else {
        return Ok(());
    };
    let folded = b.with_rollback_untouched(
        |b| {
            // The sharp corner on the old one: one vertex, the old one, in its place.
            if corner != far {
                let (old, new) = (b.vertex(far)?, b.vertex(corner)?);
                let widest = old.tolerance.max(new.tolerance);
                if old.point.distance(new.point) <= widest {
                    crate::topology::brep::p5::glue_vertices(k, b, Some(far), Some(corner), None)?;
                    vertex::set_tolerance(b, far, widest, true, true)?;
                }
            }
            with_kernel_callbacks(k, b, |k, b, env| fold_face_hairpin(k, b, env, f))
        },
        |r| matches!(r, Ok(true)),
    );
    match folded {
        Ok(true) => {}
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Ok(false) | Err(_) => return Ok(()),
    }
    b.refresh_cached_topology();
    if b.vertex(tip).is_ok() && vertex::edges(b, tip, None)?.len() == 2 {
        let edges = b.edge_list().to_vec();
        let mut ends = b.vertex_list().to_vec();
        ends.retain(|&v| v != tip);
        crate::topology::brep::p5::remove_topological_edges_and_vertices(
            k,
            b,
            Some(&edges),
            Some(&ends),
        )?;
        b.refresh_cached_topology();
    }
    Ok(())
}

/// Not upstream: the other edge of face `f` when its one loop is edge `e` and that edge, the
/// two between the same two vertices and `e`'s middle on the other within `tol`: a face of
/// no area, two edges that lie on each other.
fn coincident_partner(
    k: &Kernel,
    b: &Brep,
    f: FaceId,
    e: EdgeId,
    tol: f64,
) -> Result<Option<EdgeId>> {
    let loops = crate::topology::face::p2::loops(b, f, false, None)?;
    let [l] = loops[..] else {
        return Ok(None);
    };
    let Some(lu) = b.loop_(l)?.loopuse else {
        return Ok(None);
    };
    let uses = crate::topology::loopuse::edgeuses(b, lu, None, None)?;
    let [u0, u1] = uses[..] else {
        return Ok(None);
    };
    let (Some(e0), Some(e1)) = (eu1::edge(b, u0)?, eu1::edge(b, u1)?) else {
        return Ok(None);
    };
    let other = if e0 == e {
        e1
    } else if e1 == e {
        e0
    } else {
        return Ok(None);
    };
    let (s, t) = edge::start_end_vertices(b, e)?;
    let ends = edge::start_end_vertices(b, other)?;
    if other == e || s.is_none() || s == t || !(ends == (s, t) || ends == (t, s)) {
        return Ok(None);
    }
    let ivl = edge::interval(b, e)?;
    let pv = edge_curve(b, e)?.evaluate(k, ivl.evaluate(0.5), 0, true, false)?;
    let Some(&mid) = pv.as_slice().first() else {
        return Ok(None);
    };
    let along = edge::interval(b, other)?;
    let dropped = edge_curve(b, other)?.drop_point(
        k,
        &along,
        mid,
        None,
        tol * 10.0,
        None,
        SolverOperation::Minimize,
    );
    let d = match dropped {
        Ok(d) => d,
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Err(_) => return Ok(None),
    };
    Ok((d.success && d.distance <= tol).then_some(other))
}

/// Not upstream: face `f`, of no area between edges `survivor` and `gone` (which
/// [`coincident_partner`] found), goes, and `gone` is glued onto `survivor`, whose UV trims
/// are made anew, so the two faces that met `f` meet at `survivor`.
fn remove_sliver(
    k: &mut Kernel,
    b: &mut Brep,
    f: FaceId,
    survivor: EdgeId,
    gone: EdgeId,
) -> Result<()> {
    let orient = if edge::start_end_vertices(b, survivor)?.0 == edge::start_end_vertices(b, gone)?.0
    {
        OrientType::Same
    } else {
        OrientType::Opposite
    };
    with_kernel_callbacks(k, b, |k, b, env| {
        brep_p3::delete_face(
            k,
            b,
            env,
            &mut Marks::default(),
            f,
            DeleteFaceOptions {
                delete_edges_vertices: false,
                do_region_nesting: false,
                region_to_keep: None,
            },
        )
        .map(|_| ())
    })?;
    with_kernel_callbacks(k, b, |k, b, env| {
        glue_edges(k, b, env, survivor, orient, 0.0, gone)
    })?;
    let uses = b.edge(survivor)?.edgeuses.clone();
    for &eu in &uses {
        // (status ignored)
        ignore_status(eu1::delete_uv_trim_curve(b, eu))?;
    }
    for &eu in &uses {
        get_or_create_uv_trim_curve(k, b, eu, false, false, true)?.status?;
        if eu1::uv_trim_curve(b, eu)?.0.is_none() {
            return Err(stopped(RemovalStop::UvTrimNotMade));
        }
    }
    Ok(())
}

/// `smos_3Max`.
fn max3(a: f64, b: f64, c: f64) -> f64 {
    let ab = if a > b { a } else { b };
    if ab > c {
        ab
    } else {
        c
    }
}

/// [`bspline_part`] for a call on it: upstream calls `CreateExtendedCurve` on the curve
/// object itself, whose `GetOrCreateGwNurbPointer` runs a line's own `MakeNurb`, so a
/// line's part comes with its NURB ([`crate::curve::line::Line::base_with_nurb`]), where
/// a two-point line has none yet.
fn bspline_part_with_nurb(
    c: &Curve,
) -> Result<Option<std::borrow::Cow<'_, crate::nurbs::b_spline_curve::BSplineCurve>>> {
    if let CurveKind::Line(l) = c.kind() {
        return Ok(Some(l.base_with_nurb()?));
    }
    Ok(bspline_part(c).map(std::borrow::Cow::Borrowed))
}

/// The `SmBSplineCurve` part of a curve (`SM_CAST_PTR(SmBSplineCurve, ..)`).
fn bspline_part(c: &Curve) -> Option<&crate::nurbs::b_spline_curve::BSplineCurve> {
    match c.kind() {
        CurveKind::BSpline(c) => Some(c),
        CurveKind::Line(c) => Some(&c.base),
        CurveKind::Ellipse(c) => Some(c.base()),
        CurveKind::Hyperbola(c) => Some(c.base()),
        CurveKind::Parabola(c) => Some(c.base()),
        _ => None,
    }
}

/// The first derivative of `pCurve->Evaluate(t, 1, bFromLeft, aPV)` (non-zero tangents,
/// the default), whose status upstream ignores: a failure leaves the default-constructed
/// vector ([`Vec3::UNDEF`]).
fn curve_tangent(k: &Kernel, c: &Curve, t: f64, from_left: bool) -> Result<Vec3> {
    Ok(ignored(c.evaluate(k, t, 1, from_left, true))?
        .and_then(|pv| pv.get(1).copied())
        .unwrap_or(Vec3::UNDEF))
}

/// The edge use holding `eu`'s UV trim curve (`GetUVTrimCurve`: its own, else its
/// mate's); `None` when neither holds one.
fn uv_trim_holder(b: &Brep, eu: EdgeuseId) -> Result<Option<EdgeuseId>> {
    let (curve, holder) = eu1::uv_trim_curve(b, eu)?;
    Ok(match curve {
        None => None,
        Some(_) => holder.or(Some(eu)),
    })
}

/// An evaluation copy of `f`'s surface with out-of-bounds evaluation on (upstream turns
/// it on temporarily on the face's own `SmBSplineSurface`).
fn out_of_bounds_copy(b: &Brep, f: FaceId) -> Result<Surface> {
    let mut s = face_surface(b, f)?.clone_for_evaluation()?;
    set_out_of_bounds_enabled(&mut s, true);
    Ok(s)
}

/// Not upstream: the evaluation copy `s` of a face's surface, when it
/// is a plane, continued over `domain` (its analytic domain grown to it). The surface
/// intersector works within each surface's natural domain, and a plane's is the face's
/// own extent where the face was made at that size (an extruded profile's side): a new
/// corner past the face's edge, where the removed fillet stood, lies outside it, and the
/// trace from it stops there, a curve of no length. A plane continued is the same plane
/// with the same parameters, as the exact-only check of [`FilletRemoval::remove_face`]
/// already takes it; any other surface keeps its domain.
fn continue_plane(s: &mut Surface, domain: &Extent2d) {
    if let SurfaceKind::Plane(p) = s.kind_mut() {
        p.update_analytical_domain(domain);
    }
}

/// Not upstream: the section of two tangent faces by an end plane, where both are ruled square
/// to it: a plane square to the end plane is a line in it, a cylinder about the end plane's
/// normal a circle. Points are kept in the end plane's own coordinates (`origin`, `x`, `y`).
struct EndSection {
    origin: Point3,
    x: Vec3,
    y: Vec3,
    curves: [SectionCurve; 2],
}

/// A line (a point and a unit direction) or a circle (a centre and a radius) in the end plane.
#[derive(Clone, Copy)]
enum SectionCurve {
    Line { at: Point2, dir: Vec2 },
    Circle { centre: Point2, radius: f64 },
}

impl EndSection {
    /// The section of `tangent` by `end`, or `None` where `end` is no plane or a tangent face
    /// is not ruled square to it (then the corner needs the general solve).
    fn of(k: &Kernel, end: &Surface, tangent: [&Surface; 2], tol: f64) -> Result<Option<Self>> {
        let quadric = |s: &Surface| -> Result<Option<BlendQuadric>> {
            Ok(BlendQuadric::from_surface(k, s, s.natural_uv_domain_with_nurb(k)?.mid(), tol).ok())
        };
        let Some(e) = quadric(end)?.filter(|q| q.kind == QuadricKind::Plane) else {
            return Ok(None);
        };
        let Ok(n) = e.dir.unitize() else {
            return Ok(None);
        };
        let seed = if n.x.abs() < 0.9 { Vec3::X } else { Vec3::Y };
        let (Ok(x), origin) = (n.cross(seed).unitize(), e.point) else {
            return Ok(None);
        };
        let y = n.cross(x);
        let flat = |p: Point3| Point2::new((p - origin).dot(x), (p - origin).dot(y));
        let mut curves = [SectionCurve::Circle {
            centre: Point2::new(0.0, 0.0),
            radius: 0.0,
        }; 2];
        for (slot, s) in curves.iter_mut().zip(tangent) {
            let Some(q) = quadric(s)? else {
                return Ok(None);
            };
            *slot = match q.kind {
                QuadricKind::Plane if q.dir.dot(n).abs() <= EFF_ZERO_SQRT => {
                    let along = n.cross(q.dir);
                    let Ok(dir) = Vec2::new(along.dot(x), along.dot(y)).unitize() else {
                        return Ok(None);
                    };
                    SectionCurve::Line {
                        at: flat(q.point),
                        dir,
                    }
                }
                QuadricKind::Cylinder if q.dir.cross(n).length() <= EFF_ZERO_SQRT => {
                    SectionCurve::Circle {
                        centre: flat(q.point),
                        radius: q.radius,
                    }
                }
                _ => return Ok(None),
            };
        }
        Ok(Some(Self {
            origin,
            x,
            y,
            curves,
        }))
    }

    /// Where the two section curves cross nearest `near` (a point of the end plane), in 3D;
    /// `None` where they do not cross. Curves within `tol` of touching touch.
    fn corner(&self, near: Point3, tol: f64) -> Option<Point3> {
        let g = Point2::new(
            (near - self.origin).dot(self.x),
            (near - self.origin).dot(self.y),
        );
        let crossings = section_crossings(self.curves[0], self.curves[1], tol);
        let best = crossings
            .into_iter()
            .min_by(|a, b| a.distance(g).total_cmp(&b.distance(g)))?;
        Some(self.origin + self.x * best.x + self.y * best.y)
    }
}

/// The 2D cross product of `a` and `b`.
fn cross2(a: Vec2, b: Vec2) -> f64 {
    a.x * b.y - a.y * b.x
}

/// Where two section curves cross: none, one or two points. A line within `tol` of touching a
/// circle, or two circles within `tol` of touching, touch at one point.
fn section_crossings(a: SectionCurve, b: SectionCurve, tol: f64) -> Vec<Point2> {
    use SectionCurve::{Circle, Line};
    match (a, b) {
        (Line { at: p, dir: d }, Line { at: q, dir: e }) => {
            let den = cross2(d, e);
            if den.abs() <= EFF_ZERO_SQRT {
                return Vec::new();
            }
            vec![p + d * (cross2(q - p, e) / den)]
        }
        (Line { at, dir }, Circle { centre, radius })
        | (Circle { centre, radius }, Line { at, dir }) => {
            // the foot of the centre on the line, then half the chord either way
            let foot = at + dir * (centre - at).dot(dir);
            let off = (centre - foot).length();
            if off > radius + tol {
                return Vec::new();
            }
            if off >= radius - tol {
                // touching: the point of the circle nearest the line
                return vec![foot];
            }
            let h = (radius * radius - off * off).sqrt();
            vec![foot + dir * h, foot - dir * h]
        }
        (
            Circle {
                centre: c0,
                radius: r0,
            },
            Circle {
                centre: c1,
                radius: r1,
            },
        ) => {
            let d = c1 - c0;
            let dist = d.length();
            if dist <= EFF_ZERO_SQRT || dist > r0 + r1 + tol || dist < (r0 - r1).abs() - tol {
                return Vec::new();
            }
            let u = d * (1.0 / dist);
            if dist >= r0 + r1 - tol {
                // touching outside: the point between them on the line of centres
                return vec![c0 + u * (r0 + (dist - r0 - r1) / 2.0)];
            }
            if dist <= (r0 - r1).abs() + tol {
                // touching inside: the point on the larger circle's side
                let s = if r0 >= r1 { r0 } else { -r0 };
                return vec![c0 + u * s];
            }
            let a = (r0 * r0 - r1 * r1 + dist * dist) / (2.0 * dist);
            let h = (r0 * r0 - a * a).max(0.0).sqrt();
            let mid = c0 + u * a;
            let perp = Vec2::new(-u.y, u.x);
            vec![mid + perp * h, mid - perp * h]
        }
    }
}

/// `pVertex->SetPoint(p)` through the kernel's callbacks.
fn set_vertex_point(k: &mut Kernel, b: &mut Brep, v: VertexId, p: Point3) -> Result<()> {
    with_kernel_callbacks(k, b, |_k, b, env| {
        let this = (env.key_of)(EntityRef::Vertex(v));
        let key_of = env.key_of;
        let vertexuse_ref = |vu| key_of(EntityRef::Vertexuse(vu));
        vertex::set_point(
            b,
            v,
            p,
            &mut *env.records,
            &mut *env.attributes,
            env.context.as_deref_mut(),
            this,
            &vertexuse_ref,
        )
    })
}

/// The face-growing part of `DoRemoval`: `SetUVDomain(domain)`, then for an
/// `SmBSplineSurface` the four boundary spans expanded to it and `UpdateAnalyticalDomain`
/// (statuses ignored upstream).
fn grow_face(k: &Kernel, b: &mut Brep, f: FaceId, domain: &Extent2d) -> Result<()> {
    crate::topology::face::p2::set_uv_domain(b, f, domain)?;
    let Some(surface) = b.face_mut(f)?.surface.as_mut() else {
        return Ok(());
    };
    if !surface.is_kind_of(BSplineSurface::TYPE)? {
        return Ok(());
    }
    for (param, dir) in [
        (domain.min().x, SurfParamType::U),
        (domain.max().x, SurfParamType::U),
        (domain.min().y, SurfParamType::V),
        (domain.max().y, SurfParamType::V),
    ] {
        ignore_status(expand_boundary_span(k, f, surface, param, dir))?;
    }
    // (not upstream: the net grows but never shrinks, and can run past the face: a cylindrical
    // wall cut at a plate's top keeps its net down to the plate's bottom. The analytic domain
    // is the whole net's, or the surface would evaluate at other heights than its net does)
    let mut spanned = *domain;
    if !matches!(surface.kind(), SurfaceKind::Plane(_)) {
        spanned = spanned.union(&surface.natural_uv_domain_with_nurb(k)?);
    }
    ignore_status(update_analytical_domain(k, surface, &spanned))
}

/// `SmBSplineSurface::ExpandBoundarySpan` on a surface's `SmBSplineSurface` part, its
/// NURB made first as upstream's `GetOrCreateGwNurbPointer` makes it. `face` is the
/// face whose surface it is, named when the surface has no B-spline net.
fn expand_boundary_span(
    k: &Kernel,
    face: FaceId,
    surface: &mut Surface,
    param: f64,
    dir: SurfParamType,
) -> Result<()> {
    surface.natural_uv_domain_with_nurb(k)?;
    let kind = surface.type_string();
    let base = match surface.kind_mut() {
        SurfaceKind::BSpline(s) => s,
        SurfaceKind::Plane(p) => p.base_mut(),
        SurfaceKind::Cone(c) => c.base_mut(),
        SurfaceKind::SurfOfRevolution(s) => s.base_mut(),
        SurfaceKind::Sphere(s) => s.base_mut().base_mut(),
        SurfaceKind::Torus(s) => s.base_mut().base_mut(),
        SurfaceKind::SurfOfExtrusion(s) => s.base_mut(),
        // (the fork's SmProceduralBlend is an SmBSplineSurface: its net's span, the
        // definition and its map untouched, as ExpandBoundarySpan is not overridden; a net
        // that grew is longer than the one proved, so its reader proves it again)
        SurfaceKind::ProceduralBlend(pb) => {
            let proved = pb.net_mut().natural_uv_domain();
            let grown = pb.net_mut().expand_boundary_span(param, dir);
            if pb.net_mut().natural_uv_domain() != proved {
                pb.def.proved_with_room = false;
            }
            return grown;
        }
        // (the fork's SmBallPatch is an SmBSplineSurface too: its net)
        SurfaceKind::BallPatch(pb) => pb.net_mut(),
        _ => {
            return Err(SolidError::blend(
                OP,
                BlendFailure::SurfaceWithoutBSplineForm { face, kind },
            ))
        }
    };
    base.expand_boundary_span(param, dir)
}

/// `SmSurface::UpdateAnalyticalDomain(crNewNurbsDomain)` (virtual; not otherwise
/// ported): the analytic (STEP) domain set from the NURB domain without rebuilding the
/// NURB. `SmPlane`'s override takes the domain and drops its NURB; the surfaces of
/// revolution (cones, spheres and tori too) and of extrusion run theirs; any other
/// surface has the `SmSurface` default, which does nothing.
///
/// # Errors
///
/// Those of the overrides.
pub fn update_analytical_domain(
    k: &Kernel,
    surface: &mut Surface,
    domain: &Extent2d,
) -> Result<()> {
    match surface.kind_mut() {
        SurfaceKind::Plane(p) => {
            p.update_analytical_domain(domain);
            Ok(())
        }
        SurfaceKind::Cone(c) => c.rev.update_analytical_domain(k, domain),
        SurfaceKind::SurfOfRevolution(s) => s.update_analytical_domain(k, domain),
        SurfaceKind::Sphere(s) => s.base_mut().update_analytical_domain(k, domain),
        SurfaceKind::Torus(s) => s.base_mut().update_analytical_domain(k, domain),
        SurfaceKind::SurfOfExtrusion(s) => s.update_analytical_domain(k, domain),
        _ => Ok(()),
    }
}

/// `SmFaceRemoval::MoveVtxAndEdgeToAdjacentFace(pVtxToMove, pEdgeToMove, pFromFace)`: the
/// other edge into `vtx_to_move` that is also in `from_face` moves off it, to the other
/// end of `edge_to_move`: the two edge uses of `edge_to_move` in `from_face` (and their
/// mates) are unlinked from their loops and linked into the adjacent faces' loops,
/// taking those loops' loop uses, and the vertex uses they pass are moved from
/// `vtx_to_move` to the edge's other vertex. Only the topology changes.
///
/// # Errors
///
/// `SM_ERR` when the edge has no edge use on `from_face`; `SM_ERR_NULL_POINTER` where
/// upstream dereferences null (an edge without an end, a vertex that is neither end of the
/// edge, a missing topology link); [`SolidError::NotFound`] for a dangling id.
pub fn move_vtx_and_edge_to_adjacent_face(
    b: &mut Brep,
    vtx_to_move: VertexId,
    edge_to_move: EdgeId,
    from_face: FaceId,
) -> Result<()> {
    // Grab this before we change anything:
    let Some(opp_vtx) = edge::other_vertex(b, edge_to_move, Some(vtx_to_move))? else {
        // Upstream dereferences the null either way; name the vertex given when the edge
        // has both ends and it is neither.
        return Err(match edge::start_end_vertices(b, edge_to_move) {
            Ok((Some(a), Some(c))) if a != vtx_to_move && c != vtx_to_move => {
                stopped(RemovalStop::VertexNotOnEdge)
            }
            _ => SolidError::blend(OP, BlendFailure::EdgeWithoutVertices { edge: edge_to_move }),
        });
    };

    // Start with the edge use oriented in the direction (vtx_to_move -> edge_to_move),
    // i.e., whose vertex use corresponds to vtx_to_move.
    let Some(mut eu_to_move) = edge::edgeuse_of_face(b, edge_to_move, Some(from_face))? else {
        return Err(stopped(RemovalStop::EdgeNotOnFace));
    };
    let eu_vertex = |b: &Brep, eu: EdgeuseId| -> Result<Option<VertexId>> {
        let vu = have(eu1::vertexuse(b, eu)?, RemovalInput::EdgeUseVertexUse)?;
        Ok(b.vertexuse(vu)?.vertex)
    };
    if eu_vertex(b, eu_to_move)? != Some(vtx_to_move) {
        eu_to_move = have(eu1::mate(b, eu_to_move)?, RemovalInput::EdgeUseMate)?;
    }

    // first pass: 'Before' means CW
    relink(b, eu_to_move, vtx_to_move, opp_vtx, true)?;

    // Now repeat for the Mates.  CW and CCW get switched.
    let mate = have(eu1::mate(b, eu_to_move)?, RemovalInput::EdgeUseMate)?;
    relink(b, mate, vtx_to_move, opp_vtx, false)
}

/// One pass of [`move_vtx_and_edge_to_adjacent_face`]: `eu` leaves its loop for the
/// adjacent one (beside the radial of its clockwise neighbour in the first pass, of its
/// counterclockwise neighbour in the mates' pass) and a vertex use moves to `opp_vtx`.
fn relink(
    b: &mut Brep,
    eu: EdgeuseId,
    vtx_to_move: VertexId,
    opp_vtx: VertexId,
    first_pass: bool,
) -> Result<()> {
    let rec = b.edgeuse(eu)?;
    let (cw, ccw) = (
        have(rec.cw, RemovalInput::EdgeUseNeighbour)?,
        have(rec.ccw, RemovalInput::EdgeUseNeighbour)?,
    );

    // Make sure that this EU is not the one in the list that the EU's Loopuse points to.
    let lu = have(eu1::loopuse(b, eu)?, RemovalInput::EdgeUseLoopUse)?;
    if b.loopuse(lu)?.start == LoopuseStart::Edgeuse(Some(eu)) {
        // Just slide it around the loop by one.
        b.loopuse_mut(lu)?.start = LoopuseStart::Edgeuse(Some(ccw));
    }

    // Get the EUs in the adjacent face where eu should go,
    // and grab the vertexuse to move, before we change anything.
    let (insert_before, insert_after, vu_to_move) = if first_pass {
        let before = have(eu1::radial(b, cw)?, RemovalInput::EdgeUseRadial)?;
        let after = have(b.edgeuse(before)?.cw, RemovalInput::EdgeUseNeighbour)?;
        let vu = have(eu1::vertexuse(b, before)?, RemovalInput::EdgeUseVertexUse)?;
        (before, after, vu)
    } else {
        let after = have(eu1::radial(b, ccw)?, RemovalInput::EdgeUseRadial)?;
        let before = have(b.edgeuse(after)?.ccw, RemovalInput::EdgeUseNeighbour)?;
        let vu = have(eu1::vertexuse(b, ccw)?, RemovalInput::EdgeUseVertexUse)?;
        (before, after, vu)
    };

    // Unhitch eu from its doubly-linked EU list.
    b.edgeuse_mut(ccw)?.cw = Some(cw);
    b.edgeuse_mut(cw)?.ccw = Some(ccw);

    // Insert between Before and After.
    b.edgeuse_mut(insert_after)?.ccw = Some(eu);
    b.edgeuse_mut(insert_before)?.cw = Some(eu);
    let after_owner = b.edgeuse(insert_after)?.owner;
    {
        let rec = b.edgeuse_mut(eu)?;
        rec.cw = Some(insert_after);
        rec.ccw = Some(insert_before);
        // Change eu's Loopuse.
        rec.owner = after_owner;
    }

    // And move the Vertexuse.
    let list = &mut b.vertex_mut(vtx_to_move)?.vertexuses;
    if let Some(at) = list.iter().position(|&x| x == vu_to_move) {
        list.remove(at);
    }
    b.vertex_mut(opp_vtx)?.vertexuses.push(vu_to_move);
    b.vertexuse_mut(vu_to_move)?.vertex = Some(opp_vtx);
    Ok(())
}

/// The identities the B-rep names its geometry owners by ([`Brep::owner_identity`]),
/// without borrowing it: what [`crate::topology::brep::validation::check_brep`] checks
/// owners against.
fn owner_keys(b: &Brep) -> impl Fn(EntityRef) -> crate::geom::object::ObjectRef {
    let naming = b.naming();
    let recorded = b.geometry_owner_keys().clone();
    move |e| crate::topology::owner_identity_of(naming, recorded.get(&e).copied(), e)
}

/// `pCurve->SetOwner(pEdge)` for `e`'s curve, after `SetCurve` (or `replace_3d_curve`,
/// which names it by the edit's notification identity) has installed it: owned under the
/// edge's [`Brep::owner_identity`] as `SetCurve` left it.
fn own_edge_curve(b: &mut Brep, e: EdgeId) -> Result<()> {
    let owner = b.owner_identity(EntityRef::Edge(e));
    let brep_ref = brep_p2::brep_ref(b);
    if let Some(c) = b.edge_mut(e)?.curve.as_mut() {
        let _ = c.set_owner(Some(owner), Some(brep_ref));
    }
    Ok(())
}

/// `SmEdge::SetTrimCurve(pFace, pUVTrimCurve, dMaxDistanceToSurface, bDoValidation)`
/// (CO-PORTED, `SmEdge.cpp`): the edge's first edge use on `face` oriented
/// [`OrientType::Same`] takes `uv_curve` (`SetUVTrimCurve`, the old curve deleted); with
/// `validate` the edge's geometry is then checked, fixing tolerances
/// (`ValidateGeometry(TRUE)`).
///
/// # Errors
///
/// `SM_ERR` when no such edge use exists (and from the validation); those of
/// [`eu1::set_uv_trim_curve`].
pub fn set_trim_curve(
    k: &mut Kernel,
    b: &mut Brep,
    e: EdgeId,
    face: FaceId,
    uv_curve: Option<Curve>,
    max_distance_to_surface: f64,
    validate: bool,
) -> Result<()> {
    for eu in edge::edgeuses(b, e, None, None)? {
        // Find the Edgeuse connecting this Edge to the target Face->UpwardFaceuse
        if eu1::face(b, eu)? == Some(face) && eu1::orientation(b, eu)? == OrientType::Same {
            let arg = match uv_curve {
                Some(c) => UvTrimCurveArg::New(Box::new(c)),
                None => UvTrimCurveArg::Null,
            };
            eu1::set_uv_trim_curve(b, eu, arg, max_distance_to_surface, true, None)?;
            if validate {
                // Check the Geometry: side effects change tolerance and interval values
                with_kernel_callbacks(k, b, |k, b, _env| {
                    let keys = owner_keys(b);
                    crate::topology::brep::validation::validate_geometry(k, b, e, true, &keys)
                })?;
            }
            return Ok(());
        }
    }
    // should never arrive there
    Err(stopped(RemovalStop::NoSameUseOnFace))
}

/// `SmBrep::GlueEdges(pSurvivingEdge, eRelativeOrientation, dEdgeGap, pEdgeToDelete)`
/// (CO-PORTED, `SmBrep.cpp`): glues the lamina edge `to_delete` onto `survivor` (their
/// vertices already glued): the B-rep and the edges are notified, `to_delete`'s edge use
/// pair loses its UV trim curves and moves (orientations swapped for
/// [`OrientType::Opposite`]) into `survivor`'s list, whose tolerance grows to enclose
/// `edge_gap`, and `to_delete` is destroyed.
///
/// # Errors
///
/// `SM_ERR` when `to_delete` is not a lamina edge; `SM_ERR_NULL_POINTER` where upstream
/// dereferences null (a missing topology link or curve); those of the notifications and
/// list edits.
pub fn glue_edges(
    k: &mut Kernel,
    b: &mut Brep,
    env: &mut edge::NotifyEnv<'_>,
    survivor: EdgeId,
    relative_orientation: OrientType,
    edge_gap: f64,
    to_delete: EdgeId,
) -> Result<()> {
    // Make sure we have both lamina edges.
    if !eu1::edge_is_lamina(b, to_delete)? {
        return Err(stopped(RemovalStop::EdgeToDeleteNotLamina));
    }

    let this = Some(NotifyArg::Object(brep_p2::brep_ref(b)));
    brep_p2::notify(b, env, None, NotifyOperation::PreEdit, [this, None, None])?;
    let surv_ref = (env.key_of)(EntityRef::Edge(survivor));
    let brep_ref = brep_p2::brep_ref(b);
    edge::notify(
        b,
        survivor,
        env,
        NotifyOperation::PreEdit,
        [Some(surv_ref), Some(brep_ref), None],
    )?;
    brep_p2::notify(
        b,
        env,
        None,
        NotifyOperation::MergeInBrep,
        [
            Some(NotifyArg::Entity(EntityRef::Edge(survivor))),
            Some(NotifyArg::Entity(EntityRef::Edge(to_delete))),
            Some(NotifyArg::Object(brep_ref)),
        ],
    )?;
    // Notify faces of edge being deleted of editing operation
    for f in edge::faces(b, to_delete, None)? {
        let face_ref = (env.key_of)(EntityRef::Face(f));
        crate::topology::face::p3::notify(
            b,
            f,
            env,
            None,
            NotifyOperation::PreEdit,
            [Some(face_ref), Some(brep_ref), None],
        )?;
    }

    // Remove edgeuses from pEdgeToDelete and orient them again
    let deu1 = own(
        b.edge(to_delete)?.edgeuses.first().copied(),
        "a lamina edge has two edge uses",
    )?;
    let deu2 = have(eu1::mate(b, deu1)?, RemovalInput::EdgeUseMate)?;
    // Remove Geometry from Edgeuses
    for eu in [deu1, deu2] {
        let rec = b.edgeuse_mut(eu)?;
        rec.uv_trim_curve = None;
        rec.drop_curve_fail = None;
    }
    crate::topology::brep::p7::edge_remove(b, to_delete, deu1)?;
    crate::topology::brep::p7::edge_remove(b, to_delete, deu2)?;
    if relative_orientation == OrientType::Opposite {
        let o1 = eu1::orientation(b, deu1)?;
        let o2 = eu1::orientation(b, deu2)?;
        eu1::set_orientation(b, deu1, o2)?;
        eu1::set_orientation(b, deu2, o1)?;
    }

    // Add those edgeuses to the surviving edge
    let primary = b.edge(survivor)?.edgeuses.first().copied();
    edge::add_oriented_eu_pair(b, survivor, deu1, deu2, primary)?;

    // Set tolerance based on edge gap
    let del_tol = b.edge(to_delete)?.tolerance;
    let surv_tol = b.edge(survivor)?.tolerance;
    // (smos_Max: a > b ? a : b)
    let max_tol = if del_tol > surv_tol {
        del_tol
    } else {
        surv_tol
    };
    let mut enclosing_radius = edge_gap + max_tol;
    if enclosing_radius < edge_gap * 2.0 {
        enclosing_radius = edge_gap * 2.0;
    }
    if enclosing_radius > surv_tol * 1.1 {
        edge::set_tolerance(b, survivor, enclosing_radius, true, true)?;
    }

    // Delete the edge to delete and we are done
    edge::destroy(k, b, to_delete, env)
}

/// `SmBrep::DeleteFilletFace(pFilletFace, pd3dTol)`: removes the four-sided fillet face
/// `fillet_face` and closes the hole with the sharp edge where its tangent faces meet
/// ([`FilletRemoval::remove_face`]); `tol_3d` defaults to the face's tolerance. A ring
/// fillet goes to [`ring::RingFilletRemoval`] instead (WR-605, not upstream).
///
/// # Errors
///
/// `SM_ERR` when editing is not enabled, the face is not a removable fillet or an
/// intersection fails; those of [`FilletRemoval::remove_face`].
pub fn delete_fillet_face(
    k: &mut Kernel,
    b: &mut Brep,
    fillet_face: FaceId,
    tol_3d: Option<f64>,
) -> Result<()> {
    // check state - m_bEditingEnabled must be on
    if !b.editing_enabled() {
        return Err(editing_disabled());
    }
    let tol_3d = match tol_3d {
        Some(t) => t,
        None => crate::topology::face::p2::tolerance(b, fillet_face)?,
    };
    // Not upstream (WR-605; SolidCraft change, tangency-labs/smlib 52bfef0): a ring
    // fillet (closed rails, no ends) has its own removal. Not the fork's: the ring test
    // reads the rails' tangency, which may make UV trim curves, on a copy standing for
    // the B-rep, so a face that is no ring reaches the four-sided removal (or its
    // refusal) exactly as it was.
    let mut scratch = b.clone_standing_for_self()?;
    if ring::RingFilletRemoval::is_ring(k, &mut scratch, Some(fillet_face), TANGENCY_TOL_DEG)? {
        let mut removal = ring::RingFilletRemoval::new(fillet_face, tol_3d);
        let r = removal.remove_face(k, b);
        // (not upstream: the port's cached topology fields, true again for the caller)
        b.refresh_cached_topology();
        return r;
    }
    // Not upstream: a ring chamfer too, decided and planned on the copy, so the
    // B-rep is edited only by a planned removal and any other face is left as it was.
    if let Some(planned) =
        ring::RingFilletRemoval::planned_chamfer(k, &mut scratch, fillet_face, tol_3d)?
    {
        let r = planned.remove(k, b);
        // (not upstream: the port's cached topology fields, true again for the caller)
        b.refresh_cached_topology();
        return r;
    }
    let mut removal = FilletRemoval::new(fillet_face, tol_3d);
    let r = removal.remove_face(k, b);
    // (not upstream: the port's cached topology fields, true again for the caller)
    b.refresh_cached_topology();
    r
}

/// Tangency, in degrees; [for fillet1018.smb, Face[5]; was 0.5]. The offset's
/// `TANGENCY_TOL_DEG` is the same; the offset calls the removals, not the reverse.
const TANGENCY_TOL_DEG: f64 = 2.0;

/// A chamfer edge and the face across it, read for [`pair_meets`].
#[derive(Clone, Copy, Debug, PartialEq)]
struct Across {
    plane_normal: Option<Vec3>,
    tangent: Vec3,
    len: f64,
    straight: bool,
    /// The edge's middle.
    at: Point3,
    /// From the edge's line square to it, to the farthest vertex of the face across.
    reach: Vec3,
}

/// Whether two opposite edges of a chamfer face are its sides (the chamfer runs along them).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Meet {
    Yes,
    No,
    Unknown,
}

/// Whether opposite chamfer edges `a` and `b` lie along where their neighbouring planes meet.
fn pair_meets(a: &Across, b: &Across, tol: f64) -> Meet {
    let (Some(na), Some(nb)) = (a.plane_normal, b.plane_normal) else {
        return Meet::Unknown;
    };
    if !(a.straight && b.straight) {
        return Meet::Unknown;
    }
    // Planes a sine `s` apart part by `s` per unit length: over the longer edge, within `tol`
    // of each other, they meet in no line that is decided.
    let parallel = na.cross(nb).length() * a.len.max(b.len) <= tol;
    let along_a = a.len * a.tangent.dot(nb).abs() <= tol;
    let along_b = b.len * b.tangent.dot(na).abs() <= tol;
    if !parallel
        && along_a
        && along_b
        && past_and_narrower(a, b, nb, tol)
        && past_and_narrower(b, a, na, tol)
    {
        Meet::Yes
    } else {
        Meet::No
    }
}

/// As the ring chamfer's rules, in the section square to the edges: whether the sharp line,
/// where the face across `e` meets `other`'s (of normal `other_normal`), lies past `e` on its
/// face's continuation, and the face between the edges is narrower than the face across `e`
/// (a heuristic: a face under a chamfer is no chamfer).
fn past_and_narrower(e: &Across, other: &Across, other_normal: Vec3, tol: f64) -> bool {
    let reach = e.reach.length();
    if reach <= tol {
        return false;
    }
    let into = e.reach * (1.0 / reach);
    let turn = other_normal.dot(into);
    if turn.abs() <= EFF_ZERO {
        return false;
    }
    let sharp = other_normal.dot(other.at - e.at) / turn;
    let between = other.at - e.at;
    let width = (between - e.tangent * between.dot(e.tangent)).length();
    sharp < -tol && width + tol < reach
}

/// Which opposite pair of a chamfer's edges are its sides.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Sides {
    FirstThird,
    SecondFourth,
}

/// Decides the sides from each pair's [`Meet`]; neither or both, or an unknown pair, is refused.
fn decide_sides(m: [Meet; 2]) -> std::result::Result<Sides, R> {
    match m {
        [Meet::Yes, Meet::No] => Ok(Sides::FirstThird),
        [Meet::No, Meet::Yes] => Ok(Sides::SecondFourth),
        [Meet::Yes, Meet::Yes] => Err(R::ChamferSidesAmbiguous),
        [Meet::No, Meet::No] => Err(R::NoTangentEdge),
        _ => Err(R::ChamferSidesUndecided),
    }
}

/// Whether edge `e` is a line, or a B-spline within `tol` of its chord (`N_CrvIsLine`).
fn is_straight(b: &Brep, e: EdgeId, tol: f64) -> Result<bool> {
    let Some(c) = edge::curve(b, e)? else {
        return Ok(false);
    };
    Ok(match c.kind() {
        CurveKind::Line(_) => true,
        CurveKind::BSpline(bs) => bs.nurb_ref()?.is_line(tol),
        _ => false,
    })
}

/// Reads the chamfer `face`'s four edges into [`Across`] and decides its sides.
fn chamfer_sides(k: &Kernel, b: &Brep, face: FaceId, edges: [EdgeId; 4]) -> Result<Sides> {
    let mut across = Vec::new();
    let mut tols = Vec::new();
    for e in edges {
        // Read from the 3D curve and the faces alone: deciding makes no UV trim curve, so a
        // face that is refused is left exactly as it was.
        let mut across_face = None;
        for eu in edge::edgeuses(b, e, None, None)? {
            if let Some(f) = eu1::face(b, eu)?.filter(|&f| f != face) {
                across_face = Some(f);
                break;
            }
        }
        let f = across_face.ok_or_else(|| refused(R::EdgeNotBetweenTwoFaces))?;
        let t = b.edge(e)?.interval.evaluate(0.5);
        let tangent = curve_tangent(k, edge_curve(b, e)?, t, false)?.unitize_or_z();
        let tol = edge::tolerance(b, e)?;
        let planar = face_surface(b, f)?.is_planar(k, tol)?;
        let plane_normal = planar.is_planar.then(|| planar.normal.unitize_or_z());
        let verts = edge::vertices(b, e, None)?;
        let (len, straight) = match verts.as_slice() {
            [Some(v0), Some(v1)] => {
                let (p0, p1) = (vertex::point(b, *v0)?, vertex::point(b, *v1)?);
                (p0.distance(p1), is_straight(b, e, tol)?)
            }
            _ => (0.0, false),
        };
        let at = edge_curve(b, e)?.evaluate_point(k, t)?;
        let mut reach = Vec3::ZERO;
        for other in crate::topology::face::p4::edges(b, f, None, false, None)? {
            for v in edge::vertices(b, other, None)?.into_iter().flatten() {
                let to = vertex::point(b, v)? - at;
                let square = to - tangent * to.dot(tangent);
                if square.length() > reach.length() {
                    reach = square;
                }
            }
        }
        tols.push(tol);
        across.push(Across {
            plane_normal,
            tangent,
            len,
            straight,
            at,
            reach,
        });
    }
    let ([a0, a1, a2, a3], [t0, t1, t2, t3]) = (across.as_slice(), tols.as_slice()) else {
        return Err(defect("a chamfer's four edges are read as four"));
    };
    let meets = [
        pair_meets(a0, a2, t0.max(*t2)),
        pair_meets(a1, a3, t1.max(*t3)),
    ];
    decide_sides(meets).map_err(refused)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A lazy line (`Line::from_points`, no NURB yet, as upstream's two-point `SmLine`)
    /// as a side edge's curve: its part for `CreateExtendedCurve` comes with its NURB, and
    /// the line `(0, 0, 0)`–`(1, 0, 0)` on `[0, 1]` continued to the parameter `2` ends at
    /// `(2, 0, 0)`. The bare part has no NURB and makes no extension.
    #[test]
    fn a_lazy_line_side_curve_extends() {
        let line = crate::curve::line::Line::from_points(
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(1.0, 0.0, 0.0),
            3,
        );
        assert!(line.base().gw_nurb().is_none());
        let c = Curve::from(line);
        let bare =
            bspline_part(&c)
                .unwrap()
                .create_extended_curve(2.0, ContinuityType::CInfinity, true);
        assert!(!matches!(bare, Ok(Some(_))), "{bare:?}");
        let part = bspline_part_with_nurb(&c).unwrap().unwrap();
        let longer = part
            .create_extended_curve(2.0, ContinuityType::CInfinity, true)
            .unwrap()
            .unwrap();
        let end = longer.ends().unwrap().end;
        assert!(end.distance(Point3::new(2.0, 0.0, 0.0)) <= 1e-12, "{end:?}");
    }

    /// #38239: a blend proved with room whose net a removal grows is longer than the net
    /// proved, so its reader proves it again; one whose net already reaches keeps its proof.
    #[test]
    fn a_grown_blend_net_is_not_proved_with_room() {
        let face = FaceId::from_index(0);
        for (param, dir, kept) in [
            (0.5, SurfParamType::U, true),
            (1.0, SurfParamType::V, true),
            (1.25, SurfParamType::U, false),
            (-0.25, SurfParamType::V, false),
        ] {
            let (k, mut pb) = crate::surface::extend::test_support::round_blend(1, true);
            pb.def.proved_with_room = true;
            let mut s = Surface::from(pb);
            expand_boundary_span(&k, face, &mut s, param, dir).unwrap();
            let SurfaceKind::ProceduralBlend(pb) = s.kind() else {
                panic!("not a blend: {:?}", s.kind());
            };
            assert_eq!(pb.def.proved_with_room, kept, "{param} {dir:?}");
        }
    }

    /// #13790: removing a face while editing is off fails with the topology's typed
    /// cause, editing not enabled, under the `SM_ERR` status of the bare `Upstream` it
    /// replaced, and the body is left alone.
    #[test]
    fn removal_with_editing_off_is_a_typed_failure() {
        let mut k = Kernel::default();
        let mut b =
            crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 1.0, 1.0, 1.0)
                .unwrap();
        b.set_editing_enabled(false);
        let face = crate::topology::brep::p1::faces(&b, None).unwrap()[0];
        let error = delete_fillet_face(&mut k, &mut b, face, None).unwrap_err();
        assert_eq!(error, editing_disabled());
        assert!(!error.is_defect() && !error.is_refusal());
        assert_eq!(error.sm_status(), Some(crate::error::SM_ERR));
        assert_eq!(error.upstream_status(), Some(crate::error::SM_ERR));
        assert_eq!(crate::topology::brep::p1::faces(&b, None).unwrap().len(), 6);
    }

    /// #15019: a box's face is no fillet (no edge of it is tangent): the removal refuses it
    /// with a typed cause, a refusal no size decides, under the same `SM_ERR` status.
    #[test]
    fn removing_a_box_face_is_refused_as_no_fillet() {
        let mut k = Kernel::default();
        let mut b =
            crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 1.0, 1.0, 1.0)
                .unwrap();
        b.set_editing_enabled(true);
        let face = crate::topology::brep::p1::faces(&b, None).unwrap()[0];
        let error = delete_fillet_face(&mut k, &mut b, face, None).unwrap_err();
        assert_eq!(
            error.blend_failure(),
            Some(&BlendFailure::RemovalRefused(R::NoTangentEdge))
        );
        assert_eq!(error.kind(), crate::error::ErrorKind::NotARemovableFillet);
        assert!(error.is_refusal() && !error.is_defect() && !error.sized());
        assert_eq!(error.upstream_status(), Some(crate::error::SM_ERR));
        assert_eq!(crate::topology::brep::p1::faces(&b, None).unwrap().len(), 6);
    }

    /// An object the removal holds that is missing is a defect with the
    /// `SM_ERR_NULL_POINTER` status of upstream's `NER`, built where it is found; a
    /// missing link of the topology it walks is named and keeps that status; a stop after
    /// a failed call keeps the call's error as the cause, and an unported or cancelled
    /// call passes on as it is.
    #[test]
    fn missing_objects_and_failed_calls_are_named() {
        let before = line!();
        let missing = own::<()>(None, "held").unwrap_err();
        assert!((before..line!()).contains(&missing.failure().unwrap().origin().line()));
        assert_eq!(
            missing.blend_failure(),
            Some(&BlendFailure::Defect { why: "held" })
        );
        assert_eq!(missing.upstream_status(), Some(SM_ERR_NULL_POINTER));
        assert!(missing.is_defect() && !missing.is_refusal());
        let link = have::<()>(None, RemovalInput::EdgeUseMate).unwrap_err();
        assert_eq!(
            link.blend_failure(),
            Some(&BlendFailure::RemovalInputMissing(
                RemovalInput::EdgeUseMate
            ))
        );
        assert_eq!(link.upstream_status(), Some(SM_ERR_NULL_POINTER));
        assert!(!link.is_defect() && !link.is_refusal());
        let call = SolidError::invalid_input("blend::call", "no such face");
        let failed = stopped_after(RemovalStop::CornerNotSolved, call.clone());
        assert_eq!(
            failed.blend_failure(),
            Some(&BlendFailure::RemovalStopped(RemovalStop::CornerNotSolved))
        );
        assert_eq!(failed.upstream_status(), Some(crate::error::SM_ERR));
        assert_eq!(failed.cause(), Some(&call));
        // The stop's own kind is its class; the cause decides defect or refusal.
        assert_eq!(failed.kind(), crate::error::ErrorKind::NotFound);
        assert!(!failed.is_defect() && !failed.is_refusal());
        let over_defect = stopped_after(RemovalStop::CornerNotSolved, defect("held"));
        assert!(over_defect.is_defect() && !over_defect.is_refusal());
        let over_refusal = stopped_after(
            RemovalStop::CornerNotSolved,
            refused(R::EndEdgeMissesTangentEdges),
        );
        assert!(over_refusal.is_refusal() && !over_refusal.is_defect());
        let unported = SolidError::unported("SmX::Y", "unit");
        assert_eq!(
            stopped_after(RemovalStop::CornerNotSolved, unported.clone()),
            unported
        );
    }

    /// The side edge's run-on drop refuses only when it converged farther than `tol` from
    /// the corner: a drop that stopped, or failed, proves nothing about the line and stops
    /// the removal with a named cause (#15034 rule 5).
    #[test]
    fn the_run_on_drop_refuses_only_a_converged_drop() {
        let tol = 1e-6;
        let drop = |success, distance| DroppedPoint {
            success,
            parameter: 0.5,
            distance,
        };
        assert_eq!(run_on_drop(Ok(drop(true, 0.0)), tol), Ok(drop(true, 0.0)));
        let off = run_on_drop(Ok(drop(true, 0.1)), tol).unwrap_err();
        assert_eq!(
            off.blend_failure(),
            Some(&BlendFailure::RemovalRefused(R::CornerOffSideLine))
        );
        assert!(off.is_refusal());
        for d in [drop(false, 0.0), drop(false, 0.1)] {
            let stopped = run_on_drop(Ok(d), tol).unwrap_err();
            assert_eq!(
                stopped.blend_failure(),
                Some(&BlendFailure::RemovalStopped(RemovalStop::RunOnDropStopped))
            );
            assert!(!stopped.is_defect() && !stopped.is_refusal());
            assert_eq!(stopped.kind(), crate::error::ErrorKind::NotConverged);
        }
        let call = SolidError::invalid_input("blend::call", "no such curve");
        let failed = run_on_drop(Err(call.clone()), tol).unwrap_err();
        assert_eq!(
            failed.blend_failure(),
            Some(&BlendFailure::RemovalStopped(RemovalStop::RunOnDropFailed))
        );
        assert_eq!(failed.cause(), Some(&call));
        // a curved side edge is refused only when the drop onto it converged
        assert_eq!(
            curved_side_edge(true, None).blend_failure(),
            Some(&BlendFailure::RemovalRefused(R::SideEdgeNotStraight))
        );
        let stopped = curved_side_edge(false, None);
        assert_eq!(
            stopped.blend_failure(),
            Some(&BlendFailure::RemovalStopped(
                RemovalStop::SideEdgeDropStopped
            ))
        );
        assert_eq!(stopped.cause(), None);
    }

    /// A drop onto a curved side edge that failed with an error (exact only) stops the
    /// removal and keeps the drop's error as its cause, so the chain reaches the call that
    /// failed; a drop that only stopped has no cause to keep.
    #[test]
    fn a_failed_drop_onto_a_curved_side_edge_is_kept_as_the_cause() {
        let call = SolidError::invalid_input("curve::drop_point", "no such curve");
        let failed = curved_side_edge(false, Some(call.clone()));
        assert_eq!(
            failed.blend_failure(),
            Some(&BlendFailure::RemovalStopped(
                RemovalStop::SideEdgeDropFailed
            ))
        );
        assert_eq!(failed.kind(), crate::error::ErrorKind::Failed);
        assert!(!failed.is_refusal() && !failed.is_defect());
        assert_eq!(failed.cause(), Some(&call));
        assert_eq!(failed.root_cause(), &call);
        assert_eq!(curved_side_edge(false, None).cause(), None);
    }

    fn plane_edge(normal: Vec3, tangent: Vec3, len: f64, at: [f64; 3], reach: [f64; 3]) -> Across {
        Across {
            plane_normal: Some(normal),
            tangent,
            len,
            straight: true,
            at: Point3::new(at[0], at[1], at[2]),
            reach: Vec3::new(reach[0], reach[1], reach[2]),
        }
    }

    /// A box's vertical edge chamfer: its two long sides (8) run along z, its two short ends (1.4) along x.
    fn box_chamfer() -> [Across; 4] {
        let z = Vec3::new(0.0, 0.0, 1.0);
        let x = Vec3::new(1.0, 0.0, 0.0);
        let long = 8.0;
        // between the faces x = 10 (from y = 1) and y = 0 (from x = 9), each 9 wide
        [
            plane_edge(x, z, long, [10.0, 1.0, 4.0], [0.0, 9.0, 0.0]),
            plane_edge(
                Vec3::new(0.0, 0.0, -1.0),
                x,
                1.4,
                [9.5, 0.5, 0.0],
                [0.0, 9.0, 0.0],
            ),
            plane_edge(
                Vec3::new(0.0, -1.0, 0.0),
                z,
                long,
                [9.0, 0.0, 4.0],
                [-9.0, 0.0, 0.0],
            ),
            plane_edge(
                Vec3::new(0.0, 0.0, 1.0),
                x,
                1.4,
                [9.5, 0.5, 8.0],
                [0.0, 9.0, 0.0],
            ),
        ]
    }

    #[test]
    fn a_box_edge_chamfer_has_its_first_and_third_edges_as_sides() {
        let [e0, e1, e2, e3] = box_chamfer();
        let tol = 1e-6;
        assert_eq!(pair_meets(&e0, &e2, tol), Meet::Yes);
        assert_eq!(pair_meets(&e1, &e3, tol), Meet::No);
        assert_eq!(decide_sides([Meet::Yes, Meet::No]), Ok(Sides::FirstThird));
    }

    #[test]
    fn the_same_chamfer_with_its_loop_starting_one_edge_on_has_the_other_pair() {
        let [e0, e1, e2, e3] = box_chamfer();
        let tol = 1e-6;
        let rotated = [e1, e2, e3, e0];
        let m = [
            pair_meets(&rotated[0], &rotated[2], tol),
            pair_meets(&rotated[1], &rotated[3], tol),
        ];
        assert_eq!(m, [Meet::No, Meet::Yes]);
        assert_eq!(decide_sides(m), Ok(Sides::SecondFourth));
    }

    #[test]
    fn a_frustum_top_is_ambiguous() {
        // each opposite pair of a square frustum's top edges runs along the other's neighbour
        let a = 0.6_f64.sqrt();
        let b = 0.8_f64.sqrt();
        let y = Vec3::new(0.0, 1.0, 0.0);
        let x = Vec3::new(1.0, 0.0, 0.0);
        // each side runs 3 down its slope from the top's edge
        let top = [
            plane_edge(
                Vec3::new(a, 0.0, b),
                y,
                2.0,
                [1.0, 0.0, 0.0],
                [3.0 * b, 0.0, -3.0 * a],
            ),
            plane_edge(
                Vec3::new(0.0, a, b),
                x,
                2.0,
                [0.0, 1.0, 0.0],
                [0.0, 3.0 * b, -3.0 * a],
            ),
            plane_edge(
                Vec3::new(-a, 0.0, b),
                y,
                2.0,
                [-1.0, 0.0, 0.0],
                [-3.0 * b, 0.0, -3.0 * a],
            ),
            plane_edge(
                Vec3::new(0.0, -a, b),
                x,
                2.0,
                [0.0, -1.0, 0.0],
                [0.0, -3.0 * b, -3.0 * a],
            ),
        ];
        let tol = 1e-6;
        let m = [
            pair_meets(&top[0], &top[2], tol),
            pair_meets(&top[1], &top[3], tol),
        ];
        assert_eq!(m, [Meet::Yes, Meet::Yes]);
        assert_eq!(decide_sides(m), Err(R::ChamferSidesAmbiguous));
    }

    #[test]
    fn a_box_face_has_no_side_pair() {
        // a box face's four neighbours are the faces beside it: opposite ones are parallel
        let x = Vec3::new(1.0, 0.0, 0.0);
        let y = Vec3::new(0.0, 1.0, 0.0);
        let face = [
            plane_edge(x, y, 10.0, [10.0, 5.0, 0.0], [0.0, 0.0, -10.0]),
            plane_edge(y, x, 10.0, [5.0, 10.0, 0.0], [0.0, 0.0, -10.0]),
            plane_edge(-x, y, 10.0, [0.0, 5.0, 0.0], [0.0, 0.0, -10.0]),
            plane_edge(-y, x, 10.0, [5.0, 0.0, 0.0], [0.0, 0.0, -10.0]),
        ];
        let tol = 1e-6;
        let m = [
            pair_meets(&face[0], &face[2], tol),
            pair_meets(&face[1], &face[3], tol),
        ];
        assert_eq!(m, [Meet::No, Meet::No]);
        assert_eq!(decide_sides(m), Err(R::NoTangentEdge));
    }

    /// The front of a cube (20) under a 2 mm chamfer of its top edge: the bottom and the
    /// chamfer's plane meet 18 past it, but it is 18 wide and the chamfer 2.8.
    #[test]
    fn a_face_under_a_chamfer_is_no_chamfer() {
        let x = Vec3::new(1.0, 0.0, 0.0);
        let h = 0.5_f64.sqrt();
        let bottom = plane_edge(
            Vec3::new(0.0, 0.0, -1.0),
            x,
            20.0,
            [10.0, 0.0, 0.0],
            [0.0, 20.0, 0.0],
        );
        let chamfer = plane_edge(
            Vec3::new(0.0, -h, h),
            x,
            20.0,
            [10.0, 0.0, 18.0],
            [0.0, 2.0, 2.0],
        );
        assert_eq!(pair_meets(&bottom, &chamfer, 1e-6), Meet::No);
        // the chamfer itself, between the top (from y = 2) and the front (from z = 18)
        let top = plane_edge(
            Vec3::new(0.0, 0.0, 1.0),
            x,
            20.0,
            [10.0, 2.0, 20.0],
            [0.0, 18.0, 0.0],
        );
        let front = plane_edge(
            Vec3::new(0.0, -1.0, 0.0),
            x,
            20.0,
            [10.0, 0.0, 18.0],
            [0.0, 0.0, -18.0],
        );
        assert_eq!(pair_meets(&top, &front, 1e-6), Meet::Yes);
    }

    /// A V groove's flank (from the rim at y = -1 down to the bottom at y = 0, z = -1): the top
    /// and the other flank meet at the other rim, within the other flank, not past the bottom.
    #[test]
    fn a_groove_flank_is_no_chamfer() {
        let x = Vec3::new(1.0, 0.0, 0.0);
        let h = 0.5_f64.sqrt();
        let top = plane_edge(
            Vec3::new(0.0, 0.0, 1.0),
            x,
            20.0,
            [10.0, -1.0, 0.0],
            [0.0, -9.0, 0.0],
        );
        let other = plane_edge(
            Vec3::new(0.0, -h, h),
            x,
            20.0,
            [10.0, 0.0, -1.0],
            [0.0, 1.0, 1.0],
        );
        assert_eq!(pair_meets(&top, &other, 1e-6), Meet::No);
    }

    #[test]
    fn a_curved_neighbour_is_refused_not_guessed() {
        let [e0, e1, e2, e3] = box_chamfer();
        let curved = Across {
            plane_normal: None,
            ..e2
        };
        let tol = 1e-6;
        let m = [pair_meets(&e0, &curved, tol), pair_meets(&e1, &e3, tol)];
        assert_eq!(m, [Meet::Unknown, Meet::No]);
        assert_eq!(decide_sides(m), Err(R::ChamferSidesUndecided));
        let not_straight = Across {
            straight: false,
            ..e0
        };
        assert_eq!(pair_meets(&not_straight, &e2, tol), Meet::Unknown);
    }

    /// The end section's crossings (#33759 review): a line and a circle, or two circles, a
    /// rounding apart from touching, touch at one point (the general solve was never needed
    /// for them, and a refusal there would be new); clear of touching by more than the
    /// tolerance, none; crossing, the two closed-form points.
    #[test]
    fn end_sections_within_the_tolerance_of_touching_touch() {
        let tol = 1e-6;
        let line = |y: f64| SectionCurve::Line {
            at: Point2::new(0.0, y),
            dir: Vec2::new(1.0, 0.0),
        };
        let circle = |x: f64, r: f64| SectionCurve::Circle {
            centre: Point2::new(x, 0.0),
            radius: r,
        };
        // a line a rounding outside the circle's top touches it at the top
        let touch = section_crossings(line(2.0 + 1e-9), circle(0.0, 2.0), tol);
        assert_eq!(touch.len(), 1, "{touch:?}");
        assert!(touch[0].distance(Point2::new(0.0, 2.0)) < 1e-8, "{touch:?}");
        // clear by more than the tolerance: none
        assert!(section_crossings(line(2.0 + 1e-3), circle(0.0, 2.0), tol).is_empty());
        // crossing: x = +-sqrt(4 - 1)
        let two = section_crossings(line(1.0), circle(0.0, 2.0), tol);
        assert_eq!(two.len(), 2);
        for p in &two {
            assert!(
                (p.x.abs() - 3.0_f64.sqrt()).abs() < 1e-12 && (p.y - 1.0).abs() < 1e-12,
                "{p:?}"
            );
        }
        // circles touching outside, a rounding apart: at the point between them
        let out = section_crossings(circle(0.0, 2.0), circle(5.0 + 1e-9, 3.0), tol);
        assert_eq!(out.len(), 1, "{out:?}");
        assert!(out[0].distance(Point2::new(2.0, 0.0)) < 1e-8, "{out:?}");
        // touching inside: on the larger circle's side
        let inside = section_crossings(circle(0.0, 5.0), circle(2.0 - 1e-9, 3.0), tol);
        assert_eq!(inside.len(), 1, "{inside:?}");
        assert!(
            inside[0].distance(Point2::new(5.0, 0.0)) < 1e-8,
            "{inside:?}"
        );
        let inside = section_crossings(circle(0.0, 3.0), circle(2.0, 5.0), tol);
        assert_eq!(inside.len(), 1, "{inside:?}");
        assert!(
            inside[0].distance(Point2::new(-3.0, 0.0)) < 1e-8,
            "{inside:?}"
        );
        // apart: none
        assert!(section_crossings(circle(0.0, 2.0), circle(6.0, 3.0), tol).is_empty());
    }
}
