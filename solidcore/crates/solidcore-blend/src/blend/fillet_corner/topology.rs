//! Topology at the end of one filleted edge.
//!
//! Upstream: `source/SMLib/src/SmFilletCorner.cpp` (44–119, 443–506, 5642–5815,
//! 5990–6443, 6487–6859).
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`FilletCorner::make_nx1_corner_topology`] | `SmFilletNx1Corner::MakeCornerTopology` |
//! | [`FilletCorner::make_nx2_corner_topology`] | `SmFilletNx2Corner::MakeCornerTopology` |
//! | [`FilletCorner::make_convex_nxn_corner_topology`] | `SmFilletConvexNxNCorner::MakeCornerTopology` |
//! | `find_side_edgeuse`, `find_closed_side_edgeuse` | `sm_FindSideEdgeuse`, `sm_FindClosedSideEdgeuse` |
//! | `same_convexity_edges` | `same_convexity_edges` |
//! | `is_tangent_seam_at_vertex` | `sm_IsTangentSeamAtVertex` (fork 856b54e) |
//! | [`FilletCorner::make_closed_turn_topology`] ([`closed_turn`]) | the blend corner's closed Turn, in place of `SmFilletNx1ClosedCorner::MakeCornerTopology` (#2349) |
//! | [`FilletCorner::make_3x2_mixed_corner_topology`] ([`mixed_3x2`]) | `SmFillet3x2MixedConvexityCorner::MakeCornerTopology` |
//! | `make_4x2_concave_corner_topology` (crate, `concave_4x2`) | `SmFilletNx2Corner::Make4x2ConcaveCornerTopology` |
//! | `FilletCorner::make_end_face_mitre_topology` (crate, `end_face_mitre`) | none: the Mitre turn of two blended edges next to each other round a vertex of four, which `SmFilletNx2Corner::MakeCornerTopology` refuses |
//! | 4x3, open and degenerate corners ([`end_corners`]) | `SmFillet4x3Corner`, `SmFilletOpenCorner`, `SmFilletDegenerateCorner` `::MakeCornerTopology` |
//!
//! Deviations: the caller lends the actual target, pseudo-B-rep and solver.
//! Not the fork's (#2843): a tangent seam whose across face does not reach the other side
//! edge is no tangent end; the rail ends on it as on an edge of opposite convexity.
//! Missing topology that native dereferences is an input error. The Nx1 end rib,
//! surface extension and cap topology are in [`nx1_end`]; the mixed-convexity 4x2
//! corner's `Make4x2ConcaveCornerTopology` is in `concave_4x2`. The Nx2 corner's two solvers are resolved by the
//! caller (upstream looks them up after the 4x2 checks; the lookup has no effects).
//! An unset `sm_TestG1Continuity` angle (upstream reads it uninitialised) is an input
//! error where the mixed-convexity tests read it. The convex `NxN` corner's solvers are
//! resolved by the caller before any allocation (upstream resolves each inside its
//! vertex loop; the lookups have no effects), and its unused `GetEdges` read is
//! omitted. The Nx2 corner has no mixed-convexity 3-sided face: it mitres the blends as at
//! a corner of uniform convexity (WR-642, the fork's tangency-labs/smlib@4f06e72; formerly
//! `Kernel::fixes.fillet_mitre_concave_face_corners`). The Nx2 corner is the blend
//! corner's Turn: never tangent or blending (`SmBlendCorner::Classify` made those pairs a
//! Join), at four edges mitred without the G1 and mixed-convexity tests (WR-697, the fork's
//! smlib#113 e4083c8). A tangent side that is a tangent seam is the rail's tangent end (a rail/edge
//! crossing, the end face across the seam; WR-600, the fork's
//! tangency-labs/smlib@856b54e). There is no recursion.

mod ball;
pub mod closed_turn;
mod concave_4x2;
pub mod concave_nxn;
pub mod end_corners;
mod end_face_mitre;
pub mod end_smooth;
pub mod join;
mod mixed;
pub mod mixed_3x2;
mod swept_turn;

use crate::math::det;
pub(crate) use ball::BallTopologyEnv;

use crate::blend::fillet_corner::p1::{
    check_face_complimentary_corner_concavity, face_by_two_edgeuses, test_g1_continuity,
};
use crate::blend::fillet_corner::p3::{FilletCorner, FilletCornerKind};
use crate::blend::fillet_executive::session::{FilletObject, SolverObject};
use crate::blend::fillet_geom::p1::{
    CornerLookup, FilletBrep, FilletCornerId, FilletEdgeType, FilletVertex, FilletVertexType,
};
use crate::blend::fillet_solver::p1::FilletSolver;
use crate::error::blend::{BlendFailure, CornerInput, CornerShape, FilletSetUp};
use crate::error::{EntityRef, Failure, Result, SolidError, SM_ERR_NULL_POINTER};
use crate::intersect::point_class::PointClassType;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3, EFF_ZERO, EFF_ZERO_SQRT};
use crate::surface::surface::Surface;
use crate::topology::edge;
use crate::topology::edgeuse::{p1 as eu1, p2 as eu2, p3 as eu3};
use crate::topology::{Brep, EdgeId, EdgeuseId, FaceId, Vertex, VertexId};
use std::collections::BTreeMap;

pub mod nx1_end;

const OP: &str = "blend::fillet_corner::topology::make_nx1_corner_topology";
const OP_NX2: &str = "blend::fillet_corner::topology::make_nx2_corner_topology";
const OP_NXN: &str = "blend::fillet_corner::topology::make_convex_nxn_corner_topology";

/// Actual objects used by `SmFilletConvexNxNCorner::MakeCornerTopology`.
#[derive(Debug)]
pub struct NxNTopologyEnv<'a> {
    /// The executive's kernel.
    pub k: &'a Kernel,
    /// The target whose edge uses the corner stores.
    pub target: &'a mut Brep,
    /// The executive's actual pseudo-B-rep.
    pub pseudo: &'a mut FilletBrep,
    /// This corner's identity in the executive's corner store.
    pub corner: FilletCornerId,
    /// The loaded solver of each outward edge use, in `m_pAllEUs` order
    /// (`GetFilletSolverOfEdgeuse` of the edge use, else of its mate).
    pub solvers: Vec<&'a FilletSolver>,
}

/// Actual objects used by `SmFilletNx2Corner::MakeCornerTopology`.
#[derive(Debug)]
pub struct Nx2TopologyEnv<'a> {
    /// The executive's kernel.
    pub k: &'a Kernel,
    /// The target whose edge uses the corner stores.
    pub target: &'a mut Brep,
    /// The executive's actual pseudo-B-rep.
    pub pseudo: &'a mut FilletBrep,
    /// This corner's identity in the executive's corner store.
    pub corner: FilletCornerId,
    /// The loaded solvers of the corner's first and second filleted edge use
    /// (`GetFilletSolverOfEdgeuse`).
    pub solvers: [&'a FilletSolver; 2],
}

/// Actual objects used by `SmFilletNx1Corner::MakeCornerTopology`.
#[derive(Debug)]
pub struct Nx1TopologyEnv<'a> {
    /// The executive's kernel.
    pub k: &'a Kernel,
    /// The target whose edge uses the corner stores.
    pub target: &'a mut Brep,
    /// The executive's actual pseudo-B-rep.
    pub pseudo: &'a mut FilletBrep,
    /// This corner's identity in the executive's corner store.
    pub corner: FilletCornerId,
    /// The loaded concrete solver of the corner's filleted edge use.
    pub solver: &'a mut SolverObject,
    /// The executive's live global-merge switch.
    pub do_global_merge: &'a mut bool,
    /// The executive's `m_vExtendedSurfacesMap`.
    pub extended_surfaces: &'a mut BTreeMap<FaceId, Surface>,
    /// The executive's `m_vTopoEdges`.
    pub topo_edges: &'a mut Vec<Option<FilletObject>>,
}

fn invalid(reason: &'static str) -> SolidError {
    SolidError::invalid_input(OP, reason)
}

fn need<T>(value: Option<T>, reason: &'static str) -> Result<T> {
    value.ok_or_else(|| invalid(reason))
}

/// Why a fillet edge without its primary edge use is the kernel's fault.
const NO_PRIMARY_EU: &str = "the fillet edge just made has no primary edge use, though making a \
     fillet edge makes its primary edge use and that use's mate";

/// Why a blended edge use of the corner without a solver is the kernel's fault.
const NO_SOLVER_OF_BLENDED_EU: &str = "a blended edge use of the corner has no solver, though \
     the executive makes a solver for every edge it blends before it makes the corners";

/// Why a solver without an offset surface for a rail is the kernel's fault.
const NO_SOLVER_SURFACE: &str = "a blend's solver has no offset surface for a rail, though the \
     solver's setup makes both rails' offset surfaces before the corners are made";

/// A reviewed defect of the corner topology at `op` ([`BlendFailure::Defect`], guide rule
/// 4): `why` names the step and why it is the kernel's fault. Status `SM_ERR`, as the
/// `SE(SM_ERR)` it replaces.
#[track_caller]
fn defect(op: &'static str, why: &'static str) -> SolidError {
    SolidError::blend(op, BlendFailure::Defect { why })
}

/// [`defect`] with the status `SM_ERR_NULL_POINTER` of the `NER` it replaces: something the
/// kernel built, or found, before the corner is not there (guide rule 2).
#[track_caller]
fn missing_defect(op: &'static str, why: &'static str) -> SolidError {
    Failure::new(op, BlendFailure::Defect { why })
        .with_status(SM_ERR_NULL_POINTER)
        .into_error()
}

/// The corner's edges meet at its vertex in `shape`, which the corner topology does not
/// build ([`BlendFailure::CornerShapeNotBuilt`], guide rule 8), with the status of the site
/// it replaces.
#[track_caller]
pub(super) fn shape_not_built(op: &'static str, shape: CornerShape) -> SolidError {
    SolidError::blend(op, BlendFailure::CornerShapeNotBuilt(shape))
}

/// A corner step at `op` is given a corner, or a pseudo-B-rep, that lacks `input` or holds
/// it otherwise than the corner topology makes it, about `entity` where the step has one
/// ([`BlendFailure::CornerInputInvalid`]): invalid input, as the steps are public and read a
/// `FilletCorner` and a `FilletBrep` a caller can build. Status `status`, that of the site
/// it replaces.
#[track_caller]
pub(super) fn corner_input(
    op: &'static str,
    input: CornerInput,
    entity: Option<EntityRef>,
    status: i32,
) -> SolidError {
    // (the failure takes its entity from the cause)
    Failure::new(op, BlendFailure::CornerInputInvalid { input, entity })
        .with_status(status)
        .into_error()
}

/// A link of the fillet structures a corner step at `op` reads is not there
/// ([`BlendFailure::FilletSetUpInvalid`]), about `entity` where the step has one: invalid
/// input, as for [`corner_input`]. Status `status`, that of the site it replaces.
#[track_caller]
pub(super) fn set_up(
    op: &'static str,
    part: FilletSetUp,
    entity: Option<EntityRef>,
    status: i32,
) -> SolidError {
    let failure = Failure::new(op, BlendFailure::FilletSetUpInvalid(part));
    match entity {
        Some(at) => failure.at(at),
        None => failure,
    }
    .with_status(status)
    .into_error()
}

/// A fillet edge `e` without its original face ([`FilletSetUp::OriginalFace`] at the
/// edge, `SM_ERR_NULL_POINTER`: upstream `NER`).
#[track_caller]
pub(super) fn no_original_face(op: &'static str, e: EdgeId) -> SolidError {
    set_up(
        op,
        FilletSetUp::OriginalFace,
        Some(EntityRef::Edge(e)),
        SM_ERR_NULL_POINTER,
    )
}

fn edge_of(target: &Brep, eu: EdgeuseId) -> Result<EdgeId> {
    need(eu1::edge(target, eu)?, "edge use without edge")
}

fn radial(target: &Brep, eu: EdgeuseId) -> Result<EdgeuseId> {
    need(eu1::radial(target, eu)?, "edge use without radial")
}

fn vertex_of(target: &Brep, eu: EdgeuseId) -> Result<Option<VertexId>> {
    let vu = need(eu1::vertexuse(target, eu)?, "edge use without vertex use")?;
    Ok(target.vertexuse(vu)?.vertex)
}

pub(crate) fn find_side_edgeuse(
    target: &Brep,
    filleted: EdgeuseId,
    side: EdgeuseId,
) -> Result<Option<EdgeuseId>> {
    let filleted_edge = eu1::edge(target, filleted)?;
    let cw = need(
        eu1::cw_edgeuse(target, side)?,
        "side edge use without CW neighbour",
    )?;
    if filleted_edge == eu1::edge(target, cw)? {
        return Ok(Some(side));
    }
    let side = radial(target, side)?;
    let ccw = need(
        eu1::ccw_edgeuse(target, side)?,
        "side radial without CCW neighbour",
    )?;
    Ok((filleted_edge == eu1::edge(target, ccw)?).then_some(side))
}

/// At the free end of a grid rollover the old side can be the
/// seam onto the new support. The rail then meets the *next* edge
/// round the vertex. Only contract the seam if this edge and the
/// opposite side establish a single end face.
fn rolled_end_use(
    target: &Brep,
    filleted: EdgeuseId,
    seam: EdgeuseId,
    opposite: EdgeuseId,
    other: EdgeuseId,
    rolled: FaceId,
) -> Result<Option<EdgeuseId>> {
    if eu1::face(target, radial(target, seam)?)? != Some(rolled) {
        return Ok(None);
    }
    let Some(on) = edge::edgeuse_of_face(target, edge_of(target, opposite)?, Some(rolled))? else {
        return Ok(None);
    };
    let Some(other_use) = find_side_edgeuse(target, filleted, other)? else {
        return Ok(None);
    };
    let end = eu1::face(target, radial(target, on)?)?;
    Ok((end.is_some() && end == eu1::face(target, radial(target, other_use)?)?).then_some(on))
}

/// The side edge of an `NByOne` corner that leaves `vertex` along the filleted edge's tangent:
/// the face between them comes to a point there, so its rail crosses the side edge before the
/// vertex. A tangent seam is not one (the corner ends on it as a tangent end).
///
/// # Errors
/// Those of the edge lookups and the curve evaluations.
pub(crate) fn cusp_side_edge(
    k: &Kernel,
    target: &mut Brep,
    corner: &FilletCorner,
) -> Result<Option<EdgeId>> {
    if corner.kind != FilletCornerKind::NByOne {
        return Ok(None);
    }
    let (Some(vertex), Some(solver_eus), Some(all)) = (
        corner.vertex,
        corner.solver_eus.as_deref(),
        corner.all_eus.as_deref(),
    ) else {
        return Ok(None);
    };
    let (Some(&filleted), Some(index)) = (
        solver_eus.first(),
        solver_eus
            .first()
            .and_then(|f| all.iter().position(|eu| eu == f)),
    ) else {
        return Ok(None);
    };
    let total = all.len();
    if total < 3 {
        return Ok(None);
    }
    let filleted_edge = edge_of(target, filleted)?;
    let Some(along) = leaving_tangent(k, target, filleted_edge, vertex)? else {
        return Ok(None);
    };
    let tol_deg = crate::math::rad_to_deg(corner.tangency_tol_radians);
    let cos_tol = det::cos(corner.tangency_tol_radians);
    for side in [
        *need(
            (index + total - 1)
                .checked_rem(total)
                .and_then(|i| all.get(i)),
            "preceding side edge use",
        )?,
        *need(
            (index + 1).checked_rem(total).and_then(|i| all.get(i)),
            "following side edge use",
        )?,
    ] {
        let side_edge = edge_of(target, side)?;
        if side_edge == filleted_edge
            || check_tangential_edgeuse_at_vertex(k, target, side, vertex, tol_deg)?
        {
            continue;
        }
        let Some(out) = leaving_tangent(k, target, side_edge, vertex)? else {
            continue;
        };
        if along.dot(out) >= cos_tol {
            return Ok(Some(side_edge));
        }
    }
    Ok(None)
}

/// The unit tangent of `edge` at `vertex`, pointing away from it, taken from inside the edge
/// ([`crate::query::edge_turn::leaving_tangent`]): where the edge ends on an interior knot at
/// which its curve kinks (a trimmed edge), the span the edge keeps, never the one past it.
/// A closed edge is read at its start.
fn leaving_tangent(k: &Kernel, target: &Brep, e: EdgeId, vertex: VertexId) -> Result<Option<Vec3>> {
    use crate::query::edge_turn::{leaving_tangent as from_inside, Leaving};
    let at_start = edge::start_vertex(target, e)? == Some(vertex);
    let Leaving::Tangent(d) = from_inside(k, target, e, at_start)? else {
        return Ok(None);
    };
    let len = d.length();
    if len.is_nan() || len <= EFF_ZERO {
        return Ok(None);
    }
    Ok(Some(d * (1.0 / len)))
}

fn find_closed_side_edgeuse(
    target: &Brep,
    solver: &FilletSolver,
    side: EdgeuseId,
    rail: usize,
) -> Result<EdgeuseId> {
    let filleted = need(solver.edgeuse(0)?, "solver without first edge use")?;
    let same_vertex = vertex_of(target, side)? == vertex_of(target, filleted)?;
    let neighbour = if same_vertex {
        need(
            eu1::cw_edgeuse(target, filleted)?,
            "filleted edge use without CW neighbour",
        )?
    } else {
        need(
            eu1::ccw_edgeuse(target, filleted)?,
            "filleted edge use without CCW neighbour",
        )?
    };
    if (rail == 0) == same_vertex {
        need(eu1::mate(target, neighbour)?, "side edge use without mate")
    } else {
        Ok(neighbour)
    }
}

pub(crate) fn same_convexity_edges(
    k: &Kernel,
    target: &mut Brep,
    first: EdgeuseId,
    second: EdgeuseId,
    vertex: VertexId,
) -> Result<bool> {
    let concave = if eu2::is_convex_radial_sector(k, target, first, 5, false, 0.0)? {
        if edge::is_manifold(target, edge_of(target, first)?)? {
            let mate = need(eu1::mate(target, first)?, "filleted edge use without mate")?;
            Some(radial(target, mate)?)
        } else {
            None
        }
    } else {
        Some(first)
    };
    // Native SER(SM_ERR) returns a nonzero status through this SmBoolean.
    let Some(concave) = concave else {
        return Ok(true);
    };
    let second_edge = eu1::edge(target, second)?;
    let mut side = need(
        eu1::corner_mate_edgeuse(target, concave, Some(vertex))?,
        "concave edge use without corner mate",
    )?;
    if eu1::edge(target, side)? != second_edge {
        side = need(
            eu1::corner_mate_edgeuse(target, radial(target, concave)?, Some(vertex))?,
            "concave radial without corner mate",
        )?;
    }
    Ok(!eu2::is_convex_radial_sector(
        k, target, side, 5, false, 0.0,
    )?)
}

/// A failed callee makes the fork's `FALSE`-returning helpers answer `FALSE`; an
/// `Unported` one still propagates.
fn or_false(r: Result<bool>) -> Result<bool> {
    match r {
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Err(_) => Ok(false),
        Ok(v) => Ok(v),
    }
}

/// `sm_CheckTangentialEdgeuseAtVertex` (the fork's tangency-labs/smlib@d5ebcb3): whether
/// the two faces of `eu`'s edge meet tangentially (the same way round) at `vertex`.
pub(crate) fn check_tangential_edgeuse_at_vertex(
    k: &Kernel,
    target: &mut Brep,
    eu: EdgeuseId,
    vertex: VertexId,
    ang_tol_deg: f64,
) -> Result<bool> {
    or_false((|| {
        let e = edge_of(target, eu)?;
        if edge::is_closed(target, e)? || !edge::is_manifold(target, e)? {
            return Ok(false);
        }
        let Some(curve) = edge::curve(target, e)? else {
            return Ok(false);
        };
        let ivl = edge::interval(target, e)?;
        let (lo, hi) = (
            curve.evaluate_point(k, ivl.min())?,
            curve.evaluate_point(k, ivl.max())?,
        );
        let at = target.vertex(vertex)?.point;
        let t = if lo.distance_squared(at) <= hi.distance_squared(at) {
            ivl.min()
        } else {
            ivl.max()
        };
        check_tangential_edgeuse_at_parameter(k, target, eu, t, ang_tol_deg)
    })())
}

/// Whether the faces of the side edge meet tangentially at the actual rail crossing.
pub(crate) fn check_tangential_edgeuse_at_parameter(
    k: &Kernel,
    target: &mut Brep,
    eu: EdgeuseId,
    t: f64,
    ang_tol_deg: f64,
) -> Result<bool> {
    or_false((|| {
        let opts = eu3::BinormalOptions::default();
        let n1 = eu3::evaluate_binormal(k, target, eu, t, false, &opts)?.face_normal;
        let rad = radial(target, eu)?;
        let n2 = eu3::evaluate_binormal(k, target, rad, t, false, &opts)?.face_normal;
        Ok(n1.dot(n2) > 0.0 && n1.is_parallel_to(n2, ang_tol_deg))
    })())
}

/// WR-600 (the fork's tangency-labs/smlib@7992ec7, which the blend corner's End carries,
/// #2500): a side edge of an End's corner whose faces meet tangentially at `vertex` (a
/// bar's flat side running onto the cylinder its round end lies on) has no convexity, so
/// it is never of the opposite one: its entry of `same` (`same_convexity_edges` of each
/// side) becomes `true`. Such an edge that is also a tangent seam the rail on its side
/// crosses ([`is_tangent_seam_at_vertex`], the fork's tangency-labs/smlib@856b54e) is a
/// tangent side (`bTangentSide`, the second array): the rail's tangent end (a rail/edge
/// crossing, the end rib solved from the tangent end, the cap edge the seam's own curve).
fn tangent_sides_same_convexity(
    k: &Kernel,
    target: &mut Brep,
    filleted: EdgeuseId,
    sides: [EdgeuseId; 2],
    vertex: VertexId,
    tan_tol_deg: f64,
    mut same: [bool; 2],
) -> Result<([bool; 2], [bool; 2])> {
    let mut tangent_side = [false, false];
    for ((side, same), tangent) in sides
        .into_iter()
        .zip(same.iter_mut())
        .zip(tangent_side.iter_mut())
    {
        if check_tangential_edgeuse_at_vertex(k, target, side, vertex, tan_tol_deg)? {
            *same = true;
            *tangent = is_tangent_seam_at_vertex(k, target, filleted, side, vertex, tan_tol_deg)?;
        }
    }
    Ok((same, tangent_side))
}

/// `sm_IsTangentSeamAtVertex` (the fork's tangency-labs/smlib@856b54e, WR-600): whether the side edge of `eu` is a
/// tangent seam T at `vertex` that the rail on its side crosses, a tangent end. Its
/// faces meet tangentially at the vertex and their normal curvatures across it differ
/// (by more than `SM_EFF_ZERO_SQRT (1 + |k0| + |k1|)`), so the face across it is a
/// different surface touching the rail's face along T (a bar's flat side running into
/// the cylinder of its round end), not one surface split by a tangent edge; nor is it
/// the filleted edge's G1 continuation across the vertex, which the rail runs alongside.
/// Any failed evaluation answers `false`, as the fork's.
pub(crate) fn is_tangent_seam_at_vertex(
    k: &Kernel,
    target: &mut Brep,
    filleted: EdgeuseId,
    eu: EdgeuseId,
    vertex: VertexId,
    ang_tol_deg: f64,
) -> Result<bool> {
    if !check_tangential_edgeuse_at_vertex(k, target, eu, vertex, ang_tol_deg)? {
        return Ok(false);
    }
    or_false((|| {
        let filleted_edge = eu1::edge(target, filleted)?;
        let e = edge_of(target, eu)?;
        if test_g1_continuity(k, target, Some(vertex), filleted_edge, Some(e), ang_tol_deg)?.0 {
            return Ok(false);
        }
        let Some(curve) = edge::curve(target, e)? else {
            return Ok(false);
        };
        let ivl = edge::interval(target, e)?;
        let (lo, hi) = (
            curve.evaluate_point(k, ivl.min())?,
            curve.evaluate_point(k, ivl.max())?,
        );
        let at = target.vertex(vertex)?.point;
        let t = if lo.distance_squared(at) <= hi.distance_squared(at) {
            ivl.min()
        } else {
            ivl.max()
        };

        // each face's normal curvature across T, its binormal there, signed by the
        // faceuse normal
        let mut kappa = [0.0_f64; 2];
        let uses = [eu, radial(target, eu)?];
        let opts = eu3::BinormalOptions {
            want_uv_vector: true,
        };
        for (kappa, use_) in kappa.iter_mut().zip(uses) {
            let eval = eu3::evaluate_binormal_uv(k, target, use_, t, false, &opts)?;
            let Some(face) = eu1::face(target, use_)? else {
                return Ok(false);
            };
            let Some(surface) = target.face(face)?.surface.as_ref() else {
                return Ok(false);
            };
            let Some(uv_dir) = eval.uv_vector else {
                return Ok(false);
            };
            let derivs =
                surface.evaluate_directional_derivs(k, eval.eval.uv, uv_dir, 2, true, true)?;
            let (Some(d1), Some(d2)) = (derivs.get(1), derivs.get(2)) else {
                return Ok(false);
            };
            let speed_sq = d1.dot(*d1);
            if speed_sq < EFF_ZERO {
                return Ok(false);
            }
            *kappa = eval.eval.face_normal.dot(*d2) / speed_sq;
        }
        let [k0, k1] = kappa;
        Ok((k0 - k1).abs() > EFF_ZERO_SQRT * (1.0 + k0.abs() + k1.abs()))
    })())
}

/// `same_convexity_edges_round_vertex` (the fork's tangency-labs/smlib@d5ebcb3): whether
/// `edge2`, anywhere round the vertex, has the convexity of `first`'s edge.
pub(crate) fn same_convexity_edges_round_vertex(
    k: &Kernel,
    target: &mut Brep,
    first: EdgeuseId,
    edge2: EdgeId,
) -> Result<bool> {
    let concave = if eu2::is_convex_radial_sector(k, target, first, 5, false, 0.0)? {
        if edge::is_manifold(target, edge_of(target, first)?)? {
            let mate = need(eu1::mate(target, first)?, "filleted edge use without mate")?;
            Some(radial(target, mate)?)
        } else {
            None
        }
    } else {
        Some(first)
    };
    // Native SE(SM_ERR) returns FALSE.
    let Some(concave) = concave else {
        return Ok(false);
    };
    let Some(region) = eu1::shell(target, concave)?
        .map(|s| eu1::shell_region(target, s))
        .transpose()?
    else {
        return Ok(false);
    };
    for eu in edge::edgeuses(target, edge2, None, None)? {
        if let Some(shell) = eu1::shell(target, eu)? {
            if eu1::shell_region(target, shell)? == region {
                return Ok(!eu2::is_convex_radial_sector(k, target, eu, 5, false, 0.0)?);
            }
        }
    }
    Ok(false)
}

fn is_fillet_side_face(target: &Brep, filleted: EdgeuseId, face: Option<FaceId>) -> Result<bool> {
    if face == eu1::face(target, filleted)? {
        return Ok(true);
    }
    Ok(face == eu1::face(target, radial(target, filleted)?)?)
}

/// Whether the face across a tangent seam and the face of the other side edge are one wall
/// held as two faces at `vertex` (a cylinder cut at the level of the face it stands on, or
/// built as two cylinders that agree within the corner's tolerance), so that the seam closes
/// the corner as it does where one face reaches from it to the other side edge.
///
/// `all` are the vertex's outward edge uses in order and `index` the blended one's place;
/// `across` is the seam's edge use on the face across it from the blend and `other_side` the
/// other side edge's. It holds where:
/// - exactly one edge lies between the seam and the other side edge round the vertex (the
///   vertex has four edges), and its two faces are the face across the seam and a face of the
///   other side edge;
/// - those two faces meet tangentially at the vertex along it
///   ([`check_tangential_edgeuse_at_vertex`]): an edge that is no edge of the corner, as the
///   side edges of that kind are passed below (WR-457);
/// - the surface of the face across the seam, continued as itself, holds the whole of the
///   other side edge within `tol_3d` ([`nx1_end::continued_face_holds_edge`]). The end rib
///   and the cap are built on that surface from the seam to the other side edge, so they end
///   on that edge within the tolerance whatever the surface of the face beyond it is.
///
/// # Errors
/// Those of the topology lookups; `Unported` and a cancellation from the checks (any other
/// failure of the continuation or the coincidence check answers `false`).
#[allow(clippy::too_many_arguments)] // the corner's edge uses and its two tolerances
fn wall_in_two_faces(
    k: &Kernel,
    target: &mut Brep,
    all: &[EdgeuseId],
    index: usize,
    across: EdgeuseId,
    other_side: EdgeuseId,
    vertex: VertexId,
    tangency_tol_deg: f64,
    tol_3d: f64,
) -> Result<bool> {
    let total = all.len();
    if total != 4 {
        return Ok(false);
    }
    // the one edge use that is neither the blended edge's nor a side edge's
    let Some(&between) = all.get((index + 2) % 4) else {
        return Ok(false);
    };
    let wall = eu1::face(target, across)?;
    let beyond = [
        eu1::face(target, other_side)?,
        eu1::face(target, radial(target, other_side)?)?,
    ];
    let joined = [
        eu1::face(target, between)?,
        eu1::face(target, radial(target, between)?)?,
    ];
    let joins = wall.is_some()
        && joined.contains(&wall)
        && joined
            .iter()
            .any(|f| f.is_some() && *f != wall && beyond.contains(f));
    if !joins || !check_tangential_edgeuse_at_vertex(k, target, between, vertex, tangency_tol_deg)?
    {
        return Ok(false);
    }
    // a check that cannot be made proves no wall in common: the corner stays as it was
    or_false(nx1_end::continued_face_holds_edge(
        k, target, across, other_side, tol_3d,
    ))
}

pub(crate) fn new_corner_vertex(
    k: &Kernel,
    pseudo: &mut FilletBrep,
    corner: FilletCornerId,
) -> Result<VertexId> {
    let vertex = pseudo.brep_mut().add_unlinked_vertex_record(Vertex {
        point: Point3::ZERO,
        tolerance: 0.0,
        ..Vertex::default()
    })?;
    pseudo.insert_fillet_vertex(vertex, FilletVertex::new(k, Some(corner)));
    Ok(vertex)
}

impl FilletCorner {
    /// Construct the rails and end rib of an actual `NByOne` corner and, at a
    /// mixed-convexity corner, the extended end surface and the cap topology.
    ///
    /// Allocations and corner-list insertions occur in native order and remain
    /// visible if a later operation fails. Vertex geometry is computed later, except
    /// for the gap checks of a mixed-convexity end face spanning several faces: they
    /// end upstream's routine and are returned for the caller to run at once.
    ///
    /// # Errors
    /// Invalid topology or a different corner kind; those of the actual solver,
    /// convexity, surface-extension and pseudo-topology operations.
    pub fn make_nx1_corner_topology(
        &mut self,
        env: Nx1TopologyEnv<'_>,
    ) -> Result<Option<nx1_end::Nx1GapCheck>> {
        let Nx1TopologyEnv {
            k,
            target,
            pseudo,
            corner,
            solver: solver_object,
            do_global_merge,
            extended_surfaces,
            topo_edges,
        } = env;
        let solver = solver_object.base();
        if self.kind != FilletCornerKind::NByOne {
            return Err(invalid("requires an NByOne corner"));
        }
        let filleted = need(
            self.solver_eus
                .as_deref()
                .and_then(|eus| eus.first())
                .copied(),
            "corner without filleted edge use",
        )?;
        let geometry = solver.first_fillet_geom()?;
        let all = need(self.all_eus.as_deref(), "corner without outward edge uses")?;
        let total = all.len();
        let index = need(
            all.iter().position(|&eu| eu == filleted),
            "filleted edge use not in corner",
        )?;
        let mut sides = [
            *need(
                all.get((index + total - 1) % total),
                "preceding side edge use",
            )?,
            *need(all.get((index + 1) % total), "following side edge use")?,
        ];
        let [side0, side1] = sides;
        let closed_side = side0 == side1;
        let vertex = need(self.vertex, "corner without vertex")?;
        let same = [
            same_convexity_edges(k, target, filleted, side0, vertex)?,
            same_convexity_edges(k, target, filleted, side1, vertex)?,
        ];
        // A side edge whose faces meet tangentially at the vertex is of the filleted
        // edge's convexity with WR-600's fix (tangency-labs/smlib@7992ec7). Such an edge
        // is a tangent seam T, and the rail on its side ends at a tangent end there:
        // where it crosses T, on the edge or on T continued past the vertex
        // (`tangent_side`, tangency-labs/smlib@856b54e).
        let (mut same, mut tangent_side) = tangent_sides_same_convexity(
            k,
            target,
            filleted,
            sides,
            vertex,
            crate::math::rad_to_deg(self.tangency_tol_radians),
            same,
        )?;
        // A tangent seam closes the corner only when the face across it reaches the other
        // side edge: that face is the end face, and the end rib lies on it. With a face
        // between them (a half cylinder's end disc standing on the line where a flat runs
        // tangent into a round) nothing lies across the rail's end on that face, which
        // only touches the blend. The rail ends on the seam as on any edge of opposite
        // convexity, and the end face is the one past the other side edge (#2843).
        // One wall held as two faces is no face between them (SolidCraft #24512): where the
        // face across the seam meets the other side edge's face along the one edge between
        // them at the vertex, tangentially there, and its surface continued holds the other
        // side edge, the seam closes the corner as on one face (`wall_in_two_faces`).
        let mut seam_side = [false, false];
        if !closed_side && total > 3 {
            for kk in 0..2 {
                let other = 1 - kk;
                if !*need(tangent_side.get(kk), "side index")?
                    || *need(tangent_side.get(other), "side index")?
                {
                    continue;
                }
                let seam = *need(sides.get(kk), "side index")?;
                let seam_face = eu1::face(target, seam)?;
                // the seam's edge use on the face across it from the blend
                let seam_across = if is_fillet_side_face(target, filleted, seam_face)? {
                    radial(target, seam)?
                } else {
                    seam
                };
                let across = eu1::face(target, seam_across)?;
                let other_side = *need(sides.get(other), "side index")?;
                if across != eu1::face(target, other_side)?
                    && across != eu1::face(target, radial(target, other_side)?)?
                    && !wall_in_two_faces(
                        k,
                        target,
                        all,
                        index,
                        seam_across,
                        other_side,
                        vertex,
                        crate::math::rad_to_deg(self.tangency_tol_radians),
                        self.approx_tol_3d,
                    )?
                {
                    *need(seam_side.get_mut(kk), "side index")? = true;
                    *need(same.get_mut(kk), "convexity index")? = false;
                    *need(tangent_side.get_mut(kk), "side index")? = false;
                }
            }
        }
        // A side edge whose faces meet tangentially at the vertex (a flat top running
        // smoothly onto a round) is no edge of the corner: the corner's side edge is
        // the one reached past it round the vertex (tangency-labs/smlib@d5ebcb3, WR-457).
        let mut corner_sides = sides;
        let mut corner_total = total;
        if !closed_side && total > 3 {
            let tol_deg = crate::math::rad_to_deg(self.tangency_tol_radians);
            for kk in 0..2 {
                let other = 1 - kk;
                if *need(tangent_side.get(kk), "side index")?
                    || *need(seam_side.get(kk), "side index")?
                    || *need(same.get(other), "convexity index")?
                    || check_tangential_edgeuse_at_vertex(
                        k,
                        target,
                        *need(sides.get(other), "side index")?,
                        vertex,
                        tol_deg,
                    )?
                {
                    continue;
                }
                let behind = (index + total - 1) % total;
                let ahead = (index + 1) % total;
                let (mut idx, other_idx) = if kk == 0 {
                    (behind, ahead)
                } else {
                    (ahead, behind)
                };
                let mut skipped = 0;
                let mut passed_continuation = false;
                let mut next = *need(sides.get(kk), "side index")?;
                while total - skipped > 3 {
                    if !check_tangential_edgeuse_at_vertex(k, target, next, vertex, tol_deg)? {
                        // The filleted edge's continuation across the vertex, of the
                        // opposite convexity, is passed once as well: the overhang's rim
                        // continuing a boss's base circle past a wall. The rail on the side
                        // face runs alongside it and never meets it; the round ends on
                        // the end face past it (tangency-labs/smlib@420e47d, WR-499).
                        let filleted_edge = edge_of(target, filleted)?;
                        let next_edge = edge_of(target, next)?;
                        if passed_continuation
                            || next_edge == filleted_edge
                            || !test_g1_continuity(
                                k,
                                target,
                                Some(vertex),
                                Some(filleted_edge),
                                Some(next_edge),
                                tol_deg,
                            )?
                            .0
                            || same_convexity_edges_round_vertex(k, target, filleted, next_edge)?
                        {
                            break;
                        }
                        passed_continuation = true;
                    }
                    idx = if kk == 0 {
                        (idx + total - 1) % total
                    } else {
                        (idx + 1) % total
                    };
                    if idx == index || idx == other_idx {
                        skipped = 0;
                        break;
                    }
                    next = *need(all.get(idx), "side edge use")?;
                    skipped += 1;
                }
                if skipped > 0 {
                    let next_edge = edge_of(target, next)?;
                    // An edge reached past the tangent side edge whose own faces meet
                    // tangentially at the vertex (a bar's flat side running onto its round
                    // end, below a wall the bar's top meets) has no convexity: it is never
                    // of the opposite one, so it is the corner's edge
                    // (tangency-labs/smlib@1ff7353, WR-593).
                    if check_tangential_edgeuse_at_vertex(k, target, next, vertex, tol_deg)?
                        || same_convexity_edges_round_vertex(k, target, filleted, next_edge)?
                    {
                        *need(corner_sides.get_mut(kk), "side index")? = next;
                        *need(same.get_mut(kk), "convexity index")? = true;
                        // the end face lies past the tangent edge
                        *need(tangent_side.get_mut(kk), "side index")? = false;
                        corner_total -= skipped;
                        break;
                    }
                }
            }
        }
        let [same0, same1] = same;
        // A variable round whose radius is 0 at the vertex closes onto it: its rails end on
        // their side edges at the vertex and its end rib has no length, so at a corner of mixed
        // convexity there is no hole between the rib and the side edges' extensions to cap
        // (the cap extends the end face by 7.5 times that radius: by nothing). It ends as at a
        // corner of one convexity.
        let closes_onto_vertex = match &*solver_object {
            SolverObject::VariableRadius(vr) => {
                nx1_end::variable_radius_at_vertex(target, filleted, vr, vertex)? <= 0.0
            }
            _ => false,
        };
        let mixed = (!same0 || !same1) && !closes_onto_vertex;
        let mut end_face = None;
        let mut extend_edge = None;
        let mut turned_back = [None, None];
        let mut turned_back_past = 0.0_f64;

        for rail in 0..2 {
            let mut side = *need(sides.get(rail), "side index")?;
            let fv = new_corner_vertex(k, pseudo, corner)?;
            self.vertices.push(fv);
            let (mut side_use, solver_rail) = if closed_side {
                (find_closed_side_edgeuse(target, solver, side, rail)?, rail)
            } else {
                let found = need(
                    find_side_edgeuse(target, filleted, side)?,
                    "no side edge use intersects rail",
                )?;
                (
                    found,
                    solver.find_index_of_rail_x_side_edgeuse(target, found)?,
                )
            };
            if !mixed && total == 4 && corner_total == 4 && solver.grid_join.is_some() {
                if let Some(rolled) = solver.rolled_faces.get(solver_rail).copied().flatten() {
                    let opposite = *need(all.get((index + 2) % 4), "opposite edge use")?;
                    let other = if rail == 0 { side1 } else { side0 };
                    if let Some(on) =
                        rolled_end_use(target, filleted, side_use, opposite, other, rolled)?
                    {
                        side_use = on;
                        side = radial(target, on)?;
                        *need(sides.get_mut(rail), "side index")? = side;
                        corner_total -= 1;
                    }
                }
            }
            pseudo
                .fillet_vertex_mut(fv)?
                .set_point_class(PointClassType::Edgeuse, Some(EntityRef::Edgeuse(side_use)));
            pseudo.make_rail_edgeuse_on(
                geometry,
                solver_rail,
                Some(fv),
                crate::nurbs::b_spline_surface_n_lib::p2::OrientType::Unknown,
                None,
                CornerLookup {
                    this: Some((Some(corner), self)),
                    ..Default::default()
                },
                solver,
                target,
            )?;

            let face = eu1::face(target, side)?;
            if mixed && *need(same.get(rail), "convexity index")? {
                // At a tangent side edge the rail's end is the tangent end, where the rail
                // crosses the seam T: an event of the fillet's trace, found with the other
                // rail ends by the solver's rail/edge crossing (`RailEdgeuseIntersect`,
                // which follows T on as itself past the vertex), and the end rib starts
                // there (tangency-labs/smlib@856b54e).
                let tangent = *need(tangent_side.get(rail), "side index")?;
                let fvm = pseudo.fillet_vertex_mut(fv)?;
                fvm.set_fillet_vertex_type(if tangent {
                    FilletVertexType::RailXEdgeuse
                } else {
                    FilletVertexType::RailXExtendedEdgeuse
                });
                fvm.set_tangent_end(tangent);
                // (Past a tangent side edge, the corner's side edge.)
                let extend = *need(corner_sides.get(rail), "side index")?;
                let other = *need(corner_sides.get(1 - rail), "other side index")?;
                // At a tangent end, the face across the seam T from the rail's face, whose
                // surface the end rib lies on.
                end_face = if tangent {
                    let across = eu1::face(target, extend)?;
                    if is_fillet_side_face(target, filleted, across)? {
                        eu1::face(target, radial(target, extend)?)?
                    } else {
                        across
                    }
                } else {
                    face_by_two_edgeuses(target, Some(extend), Some(other), None)?
                };
                extend_edge = eu1::edge(target, extend)?;
                if !is_fillet_side_face(target, filleted, face)? {
                    *need(sides.get_mut(rail), "side index")? = radial(target, side)?;
                }
            } else {
                // Not upstream (solidcore-native): a rail rolled onto a face whose foot edge
                // turns back at the rolled-over edge's vertex ends where it crosses the end
                // face's surface, inside that face (`nx1_end::TurnedBack`)
                // A rail that did not roll ends there too where it crosses the end face's
                // surface on the side edge's continuation past its far end, inside its own face
                // (`nx1_end::rail_passes_side_edge_end`)
                let turned = match solver.rolled_faces.get(solver_rail).copied().flatten() {
                    Some(rolled) if mixed => nx1_end::rolled_rail_turns_back(
                        k,
                        target,
                        side,
                        vertex,
                        rolled,
                        solver.tangency_tolerance,
                    )?,
                    // a failure in the decision finds nothing: the corner is main's (main
                    // never asks this decision's queries)
                    None if mixed => match nx1_end::rail_passes_side_edge_end(
                        k,
                        target,
                        solver,
                        matches!(&*solver_object, SolverObject::ConstantRadius(_)),
                        solver_rail,
                        side,
                        vertex,
                    ) {
                        Ok(Some((tb, past))) => {
                            if past > turned_back_past {
                                turned_back_past = past;
                            }
                            Some(tb)
                        }
                        // only Unported and a cancellation pass on: any other failure,
                        // `FaceTrimsUnavailable` from the classification included, declines
                        Err(
                            e @ (SolidError::Unported { .. }
                            | SolidError::Cancelled { .. }
                            | SolidError::OutOfFuel { .. }),
                        ) => return Err(e),
                        Ok(None) | Err(_) => None,
                    },
                    _ => None,
                };
                pseudo
                    .fillet_vertex_mut(fv)?
                    .set_fillet_vertex_type(if turned.is_some() {
                        FilletVertexType::RailXExtendedEdgeuse
                    } else {
                        FilletVertexType::RailXEdgeuse
                    });
                *need(turned_back.get_mut(rail), "side index")? = turned;
                if is_fillet_side_face(target, filleted, face)? {
                    *need(sides.get_mut(rail), "side index")? = radial(target, side)?;
                }
            }
        }
        if !mixed && corner_total > 3 {
            *do_global_merge = true;
            return Ok(None);
        }
        self.finish_nx1_end(nx1_end::Nx1End {
            k,
            target,
            pseudo,
            corner,
            solver: solver_object,
            extended_surfaces,
            topo_edges,
            geometry,
            filleted,
            vertex,
            total: corner_total,
            mixed,
            same,
            seam_side,
            tangent_side,
            sides,
            end_face,
            extend_edge,
            turned_back,
            turned_back_past,
        })
    }
}

impl FilletCorner {
    /// `SmFilletNx2Corner::MakeCornerTopology`: the fillet vertices where the rails of
    /// the corner's two fillets cross its side edges, the face vertex (rail/rail
    /// intersection of a bevel) or the two mates of a mixed-convexity 3x2 corner, their rail
    /// edge uses and the corner's cross edge(s). The corner is the blend corner's Turn: its
    /// G1 and blending branches went with the Join that replaced them (#2400).
    ///
    /// Allocations and corner-list insertions occur in native order and remain visible
    /// if a later operation fails. Vertex geometry is computed later.
    ///
    /// Not upstream: at four edges with the two filleted edge uses next to each other
    /// round the vertex, the corner is the Mitre turn that ends on the face between its
    /// side edges ([`FilletCorner::make_end_face_mitre_topology`]).
    ///
    /// # Errors
    /// [`BlendFailure::CornerShapeNotBuilt`] (`SM_ERR`) for more than four edge uses around
    /// the corner, filleted edge uses not among them in a 4x2 corner, or a
    /// first blended edge not between two faces; [`BlendFailure::CornerUnbuildable`] for
    /// two filleted edges next to each other among four that are not mitred onto their end
    /// face (a side edge of the other convexity, or rails that do not cross beside the
    /// vertex); [`SolidError::InvalidInput`] for a different corner kind or missing
    /// topology upstream dereferences; those of the convexity, continuity, solver and
    /// pseudo-topology operations.
    #[allow(clippy::too_many_lines)] // one upstream routine
    pub fn make_nx2_corner_topology(&mut self, env: Nx2TopologyEnv<'_>) -> Result<()> {
        fn lookup(corner: FilletCornerId, this: &FilletCorner) -> CornerLookup<'_> {
            CornerLookup {
                this: Some((Some(corner), this)),
                ..Default::default()
            }
        }
        let Nx2TopologyEnv {
            k,
            target,
            pseudo,
            corner,
            solvers: [fil_solver1, fil_solver2],
        } = env;
        let invalid = |reason: &'static str| SolidError::invalid_input(OP_NX2, reason);
        if self.kind != FilletCornerKind::NByTwo {
            return Err(invalid("requires an NByTwo corner"));
        }
        // The fork's (WR-697, e647dac): SmBlendCorner::MakeCornerTopology builds a Swept
        // turn its own way (MakeSweptTopology); its other events are the two-blend
        // construction below
        if self
            .blend
            .is_some_and(crate::blend::blend_corner::BlendCorner::is_swept)
        {
            return self.make_swept_topology(Nx2TopologyEnv {
                k,
                target,
                pseudo,
                corner,
                solvers: [fil_solver1, fil_solver2],
            });
        }
        // The fork's (WR-697, 6fd0411): SmBlendCorner::MakeCornerTopology builds a Mixed
        // corner its own way (MakeMixedTopology)
        if self
            .blend
            .is_some_and(crate::blend::blend_corner::BlendCorner::is_mixed)
        {
            return self.make_mixed_topology(Nx2TopologyEnv {
                k,
                target,
                pseudo,
                corner,
                solvers: [fil_solver1, fil_solver2],
            });
        }
        let all = self
            .all_eus
            .clone()
            .ok_or_else(|| invalid("corner without outward edge uses"))?;
        let total = all.len();

        // no work - unhandled case - Currently we handle only 3x2 and 4x2 (and the pinch, whose
        // other edges the rails do not cross)
        if total > 4 && !self.pinch {
            return Err(shape_not_built(OP_NX2, CornerShape::MoreThanFourEdges));
        }

        // Nx2 corner, get the two filleted edgeuses from the base brep
        let (base_eu1, base_eu2) = match self.solver_eus.as_deref() {
            Some([first, second, ..]) => (*first, *second),
            _ => return Err(invalid("corner without two filleted edge uses")),
        };
        let vertex = self
            .vertex
            .ok_or_else(|| invalid("corner without vertex"))?;

        // for 4 EU case (a pinch's rails meet at the vertex, below)
        if total == 4 && !self.pinch {
            // check state: to be filleted edgeuses are on list of outward edgeuses
            let (Some(found1), Some(found2)) = (
                all.iter().position(|&eu| eu == base_eu1),
                all.iter().position(|&eu| eu == base_eu2),
            ) else {
                return Err(shape_not_built(OP_NX2, CornerShape::BlendedEdgeOffRing));
            };
            // Not upstream (which refuses them): two filleted edge uses next to each other
            // round the vertex share a face, and a face between the two side edges
            // separates their other faces: the Mitre turn that ends on that face
            if (found1 + found2) % 2 != 0 {
                return self.make_end_face_mitre_topology(Nx2TopologyEnv {
                    k,
                    target,
                    pseudo,
                    corner,
                    solvers: [fil_solver1, fil_solver2],
                });
            }
            // Check the non-filleted (side) edges for mixed convexity
            for &side in &all {
                if side == base_eu1 || side == base_eu2 {
                    continue;
                }
                if check_face_complimentary_corner_concavity(
                    k,
                    target,
                    vertex,
                    base_eu1,
                    base_eu2,
                    Some(side),
                )? {
                    return self.make_4x2_concave_corner_topology(concave_4x2::Concave4x2 {
                        k,
                        target,
                        pseudo,
                        corner,
                        solvers: [fil_solver1, fil_solver2],
                        geoms: [
                            fil_solver1.first_fillet_geom()?,
                            fil_solver2.first_fillet_geom()?,
                        ],
                        vertex,
                        base_eus: [base_eu1, base_eu2],
                        all_eus: &all,
                    });
                }
            }
            self.bevel = true;
        }

        // The corner is the blend corner's Turn (WR-697): SmBlendCorner::Classify made a pair
        // whose balls are one at the vertex a Join, so the Turn never blends here
        // (`m_bG1Case` stays FALSE; the fork's smlib#113 e4083c8, #2400). Its edges may meet
        // within the solvers' tangency tolerance (a few degrees apart, or G1 where a sharp
        // edge stands between the blends' faces): the blends still meet on their crossing. At four edges it is the two blends mitred, one
        // FILLET_X_FILLET edge; at three the edges' angle and the face corner's convexity
        // choose the mitre's kind.
        let (angle_deg, mixed_convexity) = if total == 3 && !self.pinch {
            let tangency_tol_deg = crate::math::rad_to_deg(self.tangency_tol_radians);
            let (_, angle_deg) = test_g1_continuity(
                k,
                target,
                Some(vertex),
                Some(edge_of(target, base_eu1)?),
                Some(edge_of(target, base_eu2)?),
                tangency_tol_deg,
            )?;
            let mixed_convexity = check_face_complimentary_corner_concavity(
                k, target, vertex, base_eu1, base_eu2, None,
            )?;
            (angle_deg, mixed_convexity)
        } else {
            (None, false)
        };
        let angle = || angle_deg.ok_or_else(|| invalid("edge angle at the corner is unset"));

        // Get Solvers and FilletGeoms for the two filleted edges at this vertex
        let geom1 = fil_solver1.first_fillet_geom()?;
        let geom2 = fil_solver2.first_fillet_geom()?;
        let unknown = crate::nurbs::b_spline_surface_n_lib::p2::OrientType::Unknown;

        // For the non-filleted edge(s), we expect the rails to hit it (them).
        // Create a (fillet) vertex there, along with two rail edgeuses.
        // (Not at a pinch: its rails meet at the vertex, below.)
        for &curr in &all {
            if self.pinch || curr == base_eu1 || curr == base_eu2 {
                continue;
            }
            // This edgeuse is in between two filletted edgeuses
            let side = find_side_edgeuse(target, base_eu1, curr)?;
            let fv = new_corner_vertex(k, pseudo, corner)?;
            {
                let vertex = pseudo.fillet_vertex_mut(fv)?;
                vertex.set_point_class(PointClassType::Edgeuse, side.map(EntityRef::Edgeuse));
                vertex.set_fillet_vertex_type(FilletVertexType::RailXEdgeuse);
            }
            self.vertices.push(fv);
            let side = side.ok_or_else(|| invalid("no side edge use intersects rail"))?;
            let rail = fil_solver1.find_index_of_rail_x_side_edgeuse(target, side)?;
            let other_rail =
                fil_solver2.find_index_of_rail_x_side_edgeuse(target, radial(target, side)?)?;
            pseudo.make_rail_edgeuse_on(
                geom1,
                rail,
                Some(fv),
                unknown,
                None,
                lookup(corner, self),
                fil_solver1,
                target,
            )?;
            pseudo.make_rail_edgeuse_on(
                geom2,
                other_rail,
                Some(fv),
                unknown,
                None,
                lookup(corner, self),
                fil_solver2,
                target,
            )?;
        }

        // Not upstream (#16654): two edges alone at the vertex, of one pair of faces meeting
        // there tangentially (the Turn of `FilletCorner::create`): both blends shrink to the
        // vertex, so on each face their rails meet at the vertex itself (not where the
        // rails, run on past it, cross); the mitre between those two points has no length
        // and the corner is degenerate (`check_and_fix_degeneracy`). Where edges the faces
        // run on into smoothly stand between the blends, each blend's rail on a side is on
        // its own face there (`join::join_sides`), and the two still meet at the vertex.
        if self.pinch || total == 2 {
            let vertex_id = vertex;
            let sides = if total == 2 {
                edge::faces(target, edge_of(target, base_eu1)?, None)?
                    .into_iter()
                    .map(|face| [Some(face); 2])
                    .collect::<Vec<_>>()
            } else {
                join::join_sides(target, &[base_eu1, base_eu2], &all)?
                    .0
                    .to_vec()
            };
            for [face1, face2] in sides {
                let rail = fil_solver1.find_index_of_rail_on_face(target, face1)?;
                let other_rail = fil_solver2.find_index_of_rail_on_face(target, face2)?;
                let fv = new_corner_vertex(k, pseudo, corner)?;
                {
                    let vertex = pseudo.fillet_vertex_mut(fv)?;
                    vertex.set_point_class(
                        PointClassType::Vertex,
                        Some(EntityRef::Vertex(vertex_id)),
                    );
                    vertex.set_fillet_vertex_type(FilletVertexType::OnVertex);
                }
                self.vertices.push(fv);
                pseudo.make_rail_edgeuse_on(
                    geom1,
                    rail,
                    Some(fv),
                    unknown,
                    None,
                    lookup(corner, self),
                    fil_solver1,
                    target,
                )?;
                pseudo.make_rail_edgeuse_on(
                    geom2,
                    other_rail,
                    Some(fv),
                    unknown,
                    None,
                    lookup(corner, self),
                    fil_solver2,
                    target,
                )?;
            }
            self.bevel = true;
        }

        // Create the topology for the fillet corner (a pinch's is made above).
        if total == 3 && !self.pinch {
            // Find the side EU -- the un-filleted one.
            let side = all
                .iter()
                .copied()
                .find(|&eu| eu != base_eu1 && eu != base_eu2);
            let common_face = face_by_two_edgeuses(target, Some(base_eu1), Some(base_eu2), side)?;
            let rail = fil_solver1.find_index_of_rail_on_face(target, common_face)?;
            let other_rail = fil_solver2.find_index_of_rail_on_face(target, common_face)?;
            if self.vertices.is_empty() {
                return Err(invalid("no side fillet vertex"));
            }
            let face_fv = new_corner_vertex(k, pseudo, corner)?;
            pseudo
                .fillet_vertex_mut(face_fv)?
                .set_point_class(PointClassType::Face, common_face.map(EntityRef::Face));
            self.vertices.push(face_fv);

            // A face corner of the other convexity is mitred as at a corner of uniform
            // convexity (WR-642, the fork's tangency-labs/smlib@4f06e72; upstream sweeps a
            // 3-sided face round the side edge there when the edges meet at more than 5
            // degrees). Its angle is read, as upstream's test of it read it (an unset one
            // is an input error).
            if mixed_convexity {
                angle()?;
            }
            // The new face vertex will be the intersection of the rails.
            pseudo
                .fillet_vertex_mut(face_fv)?
                .set_fillet_vertex_type(FilletVertexType::RailXRail);
            self.bevel = true;
            // the fork's (WR-634, tangency-labs/smlib@9ba2b12): the mitre at the
            // face's concave corner
            self.mitre = mixed_convexity;

            // Setup rails of fillet
            pseudo.make_rail_edgeuse_on(
                geom1,
                rail,
                Some(face_fv),
                unknown,
                None,
                lookup(corner, self),
                fil_solver1,
                target,
            )?;
            pseudo.make_rail_edgeuse_on(
                geom2,
                other_rail,
                Some(face_fv),
                unknown,
                None,
                lookup(corner, self),
                fil_solver2,
                target,
            )?;
        } else if total == 4 && !self.pinch {
            // Regular BEVEL corner
            self.bevel = true;
            self.blending = false;
        }

        // At this point, we have only one fillet (cross) edge at this corner.
        if self.vertices.len() != 2 {
            // The side loop makes one vertex per side face of the blended edges; the
            // three-edge branch adds the face vertex. With both blended uses on one closed
            // edge, the ring walk keeps one use of that edge, so at three edges a blended use
            // is off the ring and three vertices are made: name that shape, as the four-edge
            // check does. Otherwise the first blended edge is not between two faces.
            let off_ring = total == 3 && (!all.contains(&base_eu1) || !all.contains(&base_eu2));
            let shape = if off_ring {
                CornerShape::BlendedEdgeOffRing
            } else {
                CornerShape::EdgeNotBetweenTwoFaces
            };
            return Err(shape_not_built(OP_NX2, shape));
        }
        let cross = pseudo.make_fillet_edge(
            self.vertices.first().copied(),
            self.vertices.get(1).copied(),
            Some(corner),
        )?;
        let primary = need(
            eu1::primary_edgeuse(pseudo.brep(), cross)?,
            "cross edge without primary edge use",
        )?;
        let mate = need(
            eu1::mate(pseudo.brep(), primary)?,
            "cross edge without mate edge use",
        )?;
        pseudo.set_edgeuse_fillet_geom(primary, Some(geom1))?;
        pseudo.set_edgeuse_fillet_geom(mate, Some(geom2))?;
        let edge_type = if self.blending {
            FilletEdgeType::CrossSection
        } else {
            FilletEdgeType::FilletXFillet
        };
        pseudo
            .fillet_edge_mut(cross)?
            .set_fillet_edge_type(edge_type);
        self.edges.push(cross);

        // all done
        Ok(())
    }
}

impl FilletCorner {
    /// `SmFilletConvexNxNCorner::MakeCornerTopology`: one fillet vertex per face
    /// between consecutive filleted edge uses (rail/rail intersection, or a mate and a
    /// setback vertex for a setback corner), the rail edge uses of both fillets on that
    /// face, and the corner's cross edges (iso-curves of a blending corner, edges to a
    /// shared centre vertex of a three-edge bevel corner, plus the in-face edges of a
    /// setback corner).
    ///
    /// Allocations and corner-list insertions occur in native order and remain visible
    /// if a later operation fails. Vertex geometry is computed later.
    ///
    /// # Errors
    /// [`BlendFailure::CornerShapeNotBuilt`] when two consecutive edge uses share no face
    /// (`SM_ERR_NULL_POINTER`) or for a bevel corner other than three edge uses (`SM_ERR`);
    /// [`SolidError::InvalidInput`] for a different corner kind, a solver list that does
    /// not match the edge uses, or missing topology upstream dereferences; those of the
    /// solver and pseudo-topology operations.
    #[allow(clippy::too_many_lines)] // one upstream routine
    pub fn make_convex_nxn_corner_topology(&mut self, env: NxNTopologyEnv<'_>) -> Result<()> {
        fn lookup(corner: FilletCornerId, this: &FilletCorner) -> CornerLookup<'_> {
            CornerLookup {
                this: Some((Some(corner), this)),
                ..Default::default()
            }
        }
        let NxNTopologyEnv {
            k,
            target,
            pseudo,
            corner,
            solvers,
        } = env;
        let invalid = |reason: &'static str| SolidError::invalid_input(OP_NXN, reason);
        // SmFilletConcaveNxNCorner delegates its setback corners here.
        if !matches!(
            self.kind,
            FilletCornerKind::ConvexNByN | FilletCornerKind::ConcaveNByN
        ) {
            return Err(invalid("requires a convex or concave NxN corner"));
        }
        // Determine if this is a setback corner (the fork's dc757a6 drops this path, which
        // solidcore keeps, as the blend corner's Setback does not build every corner it
        // builds; `asked_setback_not_built`)
        let is_set_back = self.set_back_dist > self.approx_tol_3d * 100.0;

        // All the edges of corner are filletted
        let all = self
            .all_eus
            .clone()
            .ok_or_else(|| invalid("corner without outward edge uses"))?;
        let total_eus = all.len();
        if solvers.len() != total_eus {
            return Err(invalid("one solver per edge use required"));
        }
        let (Some(&last_eu), Some(&last_solver)) = (all.last(), solvers.last()) else {
            return Err(invalid("corner without edge uses"));
        };
        let unknown = crate::nurbs::b_spline_surface_n_lib::p2::OrientType::Unknown;

        let mut prev_eu = last_eu;
        let mut prev_solver = last_solver;
        // Create all fillet vertices
        for (&curr_eu, &curr_solver) in all.iter().zip(&solvers) {
            let common_face = face_by_two_edgeuses(target, Some(prev_eu), Some(curr_eu), None)?;
            if common_face.is_none() {
                //Unrecoverable error
                return Err(shape_not_built(OP_NXN, CornerShape::RingEdgesShareNoFace));
            }
            let prev_rail = prev_solver.find_index_of_rail_on_face(target, common_face)?;
            let curr_rail = curr_solver.find_index_of_rail_on_face(target, common_face)?;

            let curr_fv = new_corner_vertex(k, pseudo, corner)?;
            pseudo
                .fillet_vertex_mut(curr_fv)?
                .set_point_class(PointClassType::Face, common_face.map(EntityRef::Face));

            let prev_geom = prev_solver.first_fillet_geom()?;
            let curr_geom = curr_solver.first_fillet_geom()?;
            if is_set_back {
                // Will insert a new vertex before curr vert
                let new_v = new_corner_vertex(k, pseudo, corner)?;
                {
                    let fv = pseudo.fillet_vertex_mut(new_v)?;
                    fv.set_point_class(PointClassType::Face, common_face.map(EntityRef::Face));
                    fv.set_fillet_vertex_type(FilletVertexType::Mate);
                }
                self.vertices.push(new_v);
                self.vertices.push(curr_fv);
                // Setup rails of fillets
                pseudo.make_rail_edgeuse_on(
                    prev_geom,
                    prev_rail,
                    Some(new_v),
                    unknown,
                    None,
                    lookup(corner, self),
                    prev_solver,
                    target,
                )?;
                pseudo
                    .fillet_vertex_mut(curr_fv)?
                    .set_fillet_vertex_type(FilletVertexType::Setback);
                pseudo.make_rail_edgeuse_on(
                    curr_geom,
                    curr_rail,
                    Some(curr_fv),
                    unknown,
                    None,
                    lookup(corner, self),
                    curr_solver,
                    target,
                )?;
            } else {
                // Regular corner, no setbacks
                pseudo
                    .fillet_vertex_mut(curr_fv)?
                    .set_fillet_vertex_type(FilletVertexType::RailXRail);
                // Setup rails of fillets
                pseudo.make_rail_edgeuse_on(
                    prev_geom,
                    prev_rail,
                    Some(curr_fv),
                    unknown,
                    None,
                    lookup(corner, self),
                    prev_solver,
                    target,
                )?;
                pseudo.make_rail_edgeuse_on(
                    curr_geom,
                    curr_rail,
                    Some(curr_fv),
                    unknown,
                    None,
                    lookup(corner, self),
                    curr_solver,
                    target,
                )?;
                self.vertices.push(curr_fv);
            }
            prev_solver = curr_solver;
            prev_eu = curr_eu;
        }

        // Define center vert for Bevel cases
        let center_fv = if self.bevel {
            self.blending = false;
            if total_eus != 3 {
                // Will not handle other cases for now
                return Err(shape_not_built(OP_NXN, CornerShape::BevelNotOfThreeEdges));
            }
            let center = new_corner_vertex(k, pseudo, corner)?;
            pseudo
                .fillet_vertex_mut(center)?
                .set_fillet_vertex_type(FilletVertexType::FilletX2Fillets);
            Some(center)
        } else {
            // This is a blending corner (it blends all edge-fillets)
            self.blending = true;
            None
        };

        // Now, create all fillet edges
        let total = self.vertices.len();
        let vertex_at = |this: &Self, index: usize| {
            this.vertices
                .get(index)
                .copied()
                .ok_or_else(|| invalid("corner vertex index out of range"))
        };
        let mut prev_solver = last_solver;
        let mut count = 0;
        let mut curr_fv = vertex_at(self, count)?;
        for &curr_solver in &solvers {
            let prev_geom = prev_solver.first_fillet_geom()?;
            let curr_geom = curr_solver.first_fillet_geom()?;
            // Get next vertex
            count = (count + 1) % total;
            let mut next_fv = vertex_at(self, count)?;
            if is_set_back {
                // Insert a rail-rail-interpo edge
                let edge = pseudo.make_fillet_edge(Some(curr_fv), Some(next_fv), Some(corner))?;
                let Some(EntityRef::Face(common_face)) =
                    pseudo.fillet_vertex(next_fv)?.point_class_object()
                else {
                    return Err(missing_defect(
                        OP_NXN,
                        "the next corner vertex is not on a face, though the loop above set \
                         every vertex of a setback corner on the face its two edge uses share",
                    ));
                };
                {
                    let edge = pseudo.fillet_edge_mut(edge)?;
                    edge.set_fillet_edge_type(FilletEdgeType::RailRailInterpolation);
                    edge.set_original_face(Some(common_face));
                }
                self.edges.push(edge);
                curr_fv = next_fv;
                count = (count + 1) % total;
                next_fv = vertex_at(self, count)?;
            }
            let fillet_edge = if self.bevel {
                // Make edge from curr vert to center
                let edge = pseudo.make_fillet_edge(Some(curr_fv), center_fv, Some(corner))?;
                pseudo
                    .fillet_edge_mut(edge)?
                    .set_fillet_edge_type(FilletEdgeType::FilletXFillet);
                let primary = need(
                    eu1::primary_edgeuse(pseudo.brep(), edge)?,
                    "cross edge without primary edge use",
                )?;
                let mate = need(
                    eu1::mate(pseudo.brep(), primary)?,
                    "cross edge without mate edge use",
                )?;
                pseudo.set_edgeuse_fillet_geom(primary, Some(prev_geom))?;
                pseudo.set_edgeuse_fillet_geom(mate, Some(curr_geom))?;
                edge
            } else {
                // Make a cross-section (iso-curve) on fillet
                let edge = pseudo.make_fillet_edge(Some(curr_fv), Some(next_fv), Some(corner))?;
                pseudo
                    .fillet_edge_mut(edge)?
                    .set_fillet_edge_type(FilletEdgeType::CrossSection);
                let primary = need(
                    eu1::primary_edgeuse(pseudo.brep(), edge)?,
                    "cross edge without primary edge use",
                )?;
                pseudo.set_edgeuse_fillet_geom(primary, Some(curr_geom))?;
                if is_set_back {
                    pseudo
                        .fillet_vertex_mut(curr_fv)?
                        .set_mate(0, Some(next_fv));
                    pseudo
                        .fillet_vertex_mut(next_fv)?
                        .set_mate(0, Some(curr_fv));
                }
                edge
            };
            self.edges.push(fillet_edge);

            curr_fv = next_fv;
            prev_solver = curr_solver;
        }

        // Add center vertex for BEVEL case
        if let Some(center) = center_fv {
            self.vertices.push(center);
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// WR-600's peg: a bar x 0..20 of stadium section R 5, 10 high (a box and the end
    /// cylinder at x = 0), joined to a cylinder of the bar's radius about x = 20 and
    /// 20 high that is its other round end. At (20, -5, 10) the concave arc where the
    /// top meets the cylinder ends between the bar's top side edge (convex) and the
    /// vertical line where its side runs tangent into the cylinder.
    fn wr_600_sides() -> ([bool; 2], [bool; 2]) {
        use crate::boolean::api_brep::boolean_union;
        use crate::primitive::api_primitives::{create_box, create_cylinder};
        use crate::topology::{edge as edge_q, vertexuse};
        let mut k = Kernel::default();
        let block = create_box(&mut k, Point3::new(0.0, -5.0, 0.0), 20.0, 10.0, 10.0).unwrap();
        let end0 = create_cylinder(&mut k, Point3::new(0.0, 0.0, 0.0), 5.0, 10.0).unwrap();
        let post = create_cylinder(&mut k, Point3::new(20.0, 0.0, 0.0), 5.0, 20.0).unwrap();
        let bar = boolean_union(&mut k, block, end0).unwrap();
        let mut b = boolean_union(&mut k, bar, post).unwrap();
        let at = Point3::new(20.0, -5.0, 10.0);
        let vertex = crate::topology::brep::p1::vertices(&b, None)
            .unwrap()
            .into_iter()
            .find(|&v| b.vertex(v).unwrap().point.distance(at) < 1e-9)
            .unwrap();
        let ends = |b: &Brep, e: EdgeId| {
            let (s, t) = edge_q::start_end_vertices(b, e).unwrap();
            (
                b.vertex(s.unwrap()).unwrap().point,
                b.vertex(t.unwrap()).unwrap().point,
            )
        };
        let edges = crate::query::api_queries::get_edges(&b).unwrap();
        let find = |b: &Brep, pred: &dyn Fn(Point3, Point3) -> bool| {
            let e = edges
                .iter()
                .copied()
                .find(|&e| {
                    let (s, t) = ends(b, e);
                    pred(s, t)
                })
                .unwrap();
            edge_q::edgeuses(b, e, None, None)
                .unwrap()
                .into_iter()
                .find(|&eu| {
                    let vu = eu1::vertexuse(b, eu).unwrap().unwrap();
                    vertexuse::vertex(b, vu).unwrap() == Some(vertex)
                })
                .unwrap()
        };
        let tangent = find(&b, &|s, t| {
            s.x == 20.0 && t.x == 20.0 && s.y == -5.0 && t.y == -5.0 && s.z != t.z
        });
        let top = find(&b, &|s, t| {
            s.z == 10.0 && t.z == 10.0 && s.y == -5.0 && t.y == -5.0 && s.x != t.x
        });
        let arc = find(&b, &|s, t| {
            s.z == 10.0
                && t.z == 10.0
                && (s.x - 20.0).abs() < 1e-9
                && (t.x - 20.0).abs() < 1e-9
                && (s.y - t.y).abs() > 5.0
        });
        tangent_sides_same_convexity(&k, &mut b, arc, [tangent, top], vertex, 0.1, [false, false])
            .unwrap()
    }

    #[test]
    fn wr_600_tangent_side_edge_is_of_the_filleted_convexity() {
        // the tangent side edge is never of the opposite convexity; the top's convex side
        // edge keeps its reading. The tangent side edge, where the bar's flat side (no
        // curvature across it) runs into the cylinder (curvature 1/5), is a tangent seam
        // the rail crosses (tangency-labs/smlib@856b54e)
        assert_eq!(wr_600_sides(), ([true, false], [true, false]));
    }

    fn run(kind: FilletCornerKind, all: usize) -> Result<()> {
        let k = Kernel::default();
        let mut target = Brep::new();
        let mut pseudo = FilletBrep::new();
        let solver = FilletSolver::new(1e-5, 1e-3, 0.01);
        let mut corner = FilletCorner::new(kind, None, None, None, 1e-3, 0.1);
        let eus = (0..all)
            .map(|_| {
                target
                    .add_edgeuse_record(crate::topology::Edgeuse::default())
                    .unwrap()
            })
            .collect();
        corner.all_eus = Some(eus);
        corner.make_nx2_corner_topology(Nx2TopologyEnv {
            k: &k,
            target: &mut target,
            pseudo: &mut pseudo,
            corner: FilletCornerId(0),
            solvers: [&solver, &solver],
        })
    }

    fn run_nxn(kind: FilletCornerKind, all: usize, solvers: usize) -> Result<()> {
        let k = Kernel::default();
        let mut target = Brep::new();
        let mut pseudo = FilletBrep::new();
        let solver = FilletSolver::new(1e-5, 1e-3, 0.01);
        let mut corner = FilletCorner::new(kind, None, None, None, 1e-3, 0.1);
        let eus = (0..all)
            .map(|_| {
                target
                    .add_edgeuse_record(crate::topology::Edgeuse::default())
                    .unwrap()
            })
            .collect();
        corner.all_eus = Some(eus);
        corner.make_convex_nxn_corner_topology(NxNTopologyEnv {
            k: &k,
            target: &mut target,
            pseudo: &mut pseudo,
            corner: FilletCornerId(0),
            solvers: vec![&solver; solvers],
        })
    }

    #[test]
    fn convex_nxn_topology_rejects_other_kinds_and_mismatched_solvers() {
        assert!(matches!(
            run_nxn(FilletCornerKind::NByTwo, 3, 3),
            Err(SolidError::InvalidInput { .. })
        ));
        assert!(matches!(
            run_nxn(FilletCornerKind::ConvexNByN, 3, 2),
            Err(SolidError::InvalidInput { .. })
        ));
        assert!(matches!(
            run_nxn(FilletCornerKind::ConvexNByN, 0, 0),
            Err(SolidError::InvalidInput { .. })
        ));
    }

    #[test]
    fn nx2_topology_rejects_other_kinds_and_more_than_four_edge_uses() {
        assert!(matches!(
            run(FilletCornerKind::NByOne, 3),
            Err(SolidError::InvalidInput { .. })
        ));
        let err = run(FilletCornerKind::NByTwo, 5).unwrap_err();
        assert!(!matches!(err, SolidError::InvalidInput { .. }), "{err:?}");
        assert!(matches!(
            run(FilletCornerKind::NByTwo, 3),
            Err(SolidError::InvalidInput { .. })
        ));
    }

    /// A unit box's first edge, from P0 to P1, its curve replaced by the polyline P0 - n, P0,
    /// P1, P1 + n (n square to the edge) with knots 0.25 at P0 and 0.75 at P1, and the edge
    /// trimmed to [0.25, 0.75]: each end lies on an interior knot where the curve turns a
    /// right angle, as a seam trimmed out of a longer kinked curve. Each end's leaving tangent
    /// (the one `seam_pair` and `cusp_sides` compare) is the trim's own span: P0 to P1 at the
    /// start (control: read inside before as now), P1 to P0 at the end (it was read on the
    /// span past the trim, along -n).
    #[test]
    fn leaving_tangent_reads_the_span_inside_a_trim_at_a_kinked_knot() {
        use crate::curve::curve::Curve;
        use crate::geom::extent1d::Extent1d;
        use crate::nurbs::b_spline_curve::BSplineCurve;
        use crate::nurbs::nurbs_crv::allocate_nurb_curve;
        use crate::primitive::api_primitives::create_box;
        let mut k = Kernel::default();
        let mut b = create_box(&mut k, Point3::ZERO, 1.0, 1.0, 1.0).unwrap();
        let e = b.edges().ids().next().unwrap();
        let (v0, v1) = edge::start_end_vertices(&b, e).unwrap();
        let (v0, v1) = (v0.unwrap(), v1.unwrap());
        let (p0, p1) = (b.vertex(v0).unwrap().point, b.vertex(v1).unwrap().point);
        let along = (p1 - p0).unitize().unwrap();
        let n = if along.cross(Vec3::Z).length() > 0.5 {
            along.cross(Vec3::Z)
        } else {
            along.cross(Vec3::X)
        };
        let mut cur = allocate_nurb_curve(3, 1, 5).unwrap();
        let points = [p0 + n * -1.0, p0, p1, p1 + n];
        for (d, s) in cur.cpts_mut().iter_mut().zip(points) {
            d.x = s.x;
            d.y = s.y;
            d.z = s.z;
            d.w = -f64::MAX;
        }
        let knots = [0.0, 0.0, 0.25, 0.75, 1.0, 1.0];
        cur.knots_mut().copy_from_slice(&knots);
        let rec = b.edge_mut(e).unwrap();
        rec.curve = Some(Curve::from(BSplineCurve::from_nurb(cur, 3, false)));
        rec.interval = Extent1d::from_min_max(0.25, 0.75);
        let at_start = leaving_tangent(&k, &b, e, v0).unwrap().unwrap();
        let at_end = leaving_tangent(&k, &b, e, v1).unwrap().unwrap();
        assert!((at_start - along).length() < 1e-12, "{at_start:?}");
        assert!((at_end - along * -1.0).length() < 1e-12, "{at_end:?}");
        // a vertex the edge does not start at is read at the edge's end, without error
        let off = b.vertices().ids().find(|&v| v != v0 && v != v1).unwrap();
        let at_off = leaving_tangent(&k, &b, e, off).unwrap().unwrap();
        assert!((at_off - at_end).length() < 1e-12, "{at_off:?}");
    }
}
