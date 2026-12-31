//! The blend corner's End (the fork's `SmBlendCornerEnd.cpp`): the End at a smooth vertex,
//! the End's edges, and the refusal of a rail that runs past its side edge.
//!
//! Upstream: none. The fork's `source/SMLib/src/SmBlendCornerEnd.cpp`,
//! `source/SMLib/inc/SmBlendCorner.h` (tangency-labs/smlib `41a39ec`, `54a4ee7`, `63c7962`, smlib#124).
//!
//! | Rust                              | Fork                                      |
//! |-----------------------------------|-------------------------------------------|
//! | [`end_at_smooth_vertex`], [`continuing_edges`] | `SmBlendCorner::EndAtSmoothVertex` (its test, with every edge it finds: solidcore's) |
//! | [`calc_end_edge_geom`]            | `SmBlendCorner::CalcEndEdgeGeom` (before the base `CalcCornerEdgeGeom`) |
//! | `calc_end_cap_edges` (private)    | `SmBlendCorner::CalcEndCapEdges`          |
//! | `ball_touching_at` (private)      | `SmBlendCorner::BallTouchingAt` (54a4ee7 splits it out of 41a39ec's `RadiusReachingSideEdgeEnd`), G's surface continued exactly (#17780) and `on_g` tested to G's zone tolerance (#21938; not the fork's) |
//! | `radius_reaching_side_edge_end`, `max_ball_over_side_edge` (private) | `SmBlendCorner::RadiusReachingSideEdgeEnd`; interior peak when the side edge's far end lies back on G (#21938; not the fork's) |
//! | `refuse_end_past_side_edge` (private) | `SmBlendCorner::RefuseEndPastSideEdge` |
//! | `cap_end_whose_rail_misses_side_edge`, `MissedEnd`, `SweptEdgeContext`, `rail_edge_at` (private) | none (a rail that never reaches its side edge, which turns back short of it, ends the round run on past the vertex square to its centre line where the side edge is nearest the rail, with the smooth End's cap; at the vertex where the edge does not dip) |
//! | `blend_face_closes_at` (private) | none (a face of the blended edge closes to a point at the vertex, as a chamfer narrowing to nothing where its top edge runs tangent into a cone's circle: no End at a smooth vertex; the rail on that face crosses onto the face beyond, which meets the blend's other face there too, where the End is) |
//! | `side_edgeuse_at_vertex` (private) | none (the side edge at the vertex of an End whose rail's end was last looked for past the side edge's far end) |
//! | `end_rail_on_rolled_edge_end` (private) | none (#24374: a rail rolled onto a sharp edge ends where that edge ends on the end face; asked before `RefuseEndOverflowingSideEdge` too) |
//! | `blend_runs_out_past_vertex` (private) | none (a round run on past a smooth vertex keeps going past its side edge's end) |
//! | [`describe_end_past_side_edge`]   | `SmBlendCorner::DescribeEndPastSideEdge`  |
//! | `refuse_end_overflowing_side_edge` (private), [`describe_end_overflowing_side_edge`] | `SmBlendCorner::RefuseEndOverflowingSideEdge` (54a4ee7, 63c7962) |
//! | [`side_edgeuse_across_seam_vertex`] | `sm_SideEdgeuseAcrossSeamVertex` (`SmBlendCorner.cpp`, 63c7962) |
//! | [`side_edge_chain_to`]            | `SmBlendCorner::SideEdgeChainTo` (63c7962) |
//! | [`fit_of_end_past_side_edges`]    | `SmBlendCorner::FitOfEndPastSideEdges`    |
//! | [`create_end_cap_patch`]          | `SmBlendCorner::CreateEndPatchOfEnd`'s `SM_BEND_AT_SMOOTH` branch |
//! | [`end_awaits_rollover`], [`end_can_await_rollover`], [`end_past_tangent_edge`], `end_rolls_over`, `ends_in_tangent_edge` (private) | none (#2406: the End's rail rolls over a tangent edge first) |
//! | [`side_edgeuse_across_rolled_edge`] | none (solidcore-native tangent rollover: a rail rolled over a tangent edge the whole length ends on the next side edge) |
//! | `seam_edgeuse_across_rolled_edge`, `leaves_vertex` (private) | none (#43033: the same where the side edge is a closed wall's seam) |
//! | `rail_rolls_on_past_side_edge` (private) | none (#15767: a rail past a side edge's end that rolls on over a smooth edge there) |
//! | `end_section_rolls_over` (private) | none (#15767: the roll-over lies wholly before the end face) |
//! | [`place_rolled_rail_end`]         | none (#2406: a rail end not reached on the End's plane before the rollover) |
//! | `side_edge_in_cap` (private)      | none (#2406: a cap edge along a side edge in the cap's plane) |
//! | [`EndEdges`], `end_face_runs_on_past_side_edge`, `rail_face` (private) | none: an end face running on tangentially past the side edge is the global merge's, not refused |
//! | `classify_rail_end` (private), `rail_end_on_surfaces` (crate) | none (an End's rail end off its side face at the face's zone solved on the faces, and classified there) |
//! | [`bend`] | none (tangency-labs/solidcraft#43530: a bend past 2 degrees between straight edges is a corner, not a smooth vertex) |
//! | `run_on_leaves_the_part` (private) | none (#2656: a blend run on past a smooth vertex that runs out of the part ends on the end face, not capped) |
//! | `depth_under_edge_continued` (private) | none (a bend at the smooth vertex that takes the continuing edge to the far side of the blended edge continued: the part stands across the blend run on, which is capped) |
//! | `runs_on_across_seam` (private), [`RUNS_ON_ACROSS_SEAM`] | none (#2864: a round does not end at a seam's vertex; a variable round's End there is refused, every other blend runs on across it) |
//! | [`largest_ball_ending_on_end_face`], [`describe_end_passing_over_end_face`], `ball_touching_on` (crate) | none (SolidCraft #19454: an End on its end face whose contact line passes over that face, which falls away under the round, is refused naming the largest ball whose rail still ends on it; asked only after the End failed) |
//!
//! Deviations: the fork's `NoteError(SM_FILERR_NO_ROOM, ...)` and `NoteFitRadius` before
//! `SM_ERR` are returned ([`EndRefusal`]) for the executive's caller to note, which then
//! returns `SM_ERR`. Solvers come through [`SweptSolvers`]. The bisection runs at most
//! 100 steps and the golden section 200, as the fork's; the side edge's chain at most
//! [`SIDE_EDGE_CHAIN_STEPS`] (the fork's 64) and `CalcRailIntEdgeuse`'s continuation along
//! it the same (the fork's recursion there has no bound). No recursion (WR-697).

pub mod bend;

use super::swept::SweptSolvers;
use super::{
    bad_input, bad_input_with, bad_setup, edge_use_without_edge, edge_use_without_face,
    edge_without_curve, face_without_surface, missing_defect, solver_input, unbuildable,
    unbuildable_with,
};
use crate::blend::fillet_cliff_overflow::distance_to_surface;
use crate::blend::fillet_corner::p3::CornerPatchEnv;
use crate::blend::fillet_corner::p3::FilletCorner;
use crate::blend::fillet_corner::topology::new_corner_vertex;
use crate::blend::fillet_corner::topology::same_convexity_edges_round_vertex;
use crate::blend::fillet_corner::topology::{
    check_tangential_edgeuse_at_vertex, find_side_edgeuse, same_convexity_edges,
};
use crate::blend::fillet_geom::p1::{
    FilStatus, FilletBrep, FilletCornerId, FilletEdgeType, FilletSolverId, FilletVertexType,
};
use crate::blend::fillet_geom::p2::{srf_srf_intersection, SrfSrfOptions};
use crate::blend::fillet_geom::p4::set_edge_curve;
use crate::blend::fillet_solver::p1::{FilletSolver, OffsetSurfaceSlot};
use crate::blend::fillet_solver::p5::is_concave_edge;
use crate::curve::curve::{Curve, CurveKind};
use crate::error::blend::{
    BlendFailure, CornerInput, CornerShape, CornerStep, FilletSetUp, SolverFailure,
};
use crate::error::topology::TopologyFailure;
use crate::error::{EntityRef, Reason, Result, SolidError, SM_ERR_NULL_POINTER};
use crate::geom::assert_array::c_general;
use crate::geom::extent1d::Extent1d;
use crate::geom::extent3d::Extent3d;
use crate::geom::global_solver::SolverOperation;
use crate::geom::tol::zone_tol3d;
use crate::intersect::point_class::{PointClassType, PointClassification};
use crate::kernel::Kernel;
use crate::math::det;
use crate::math::{rad_to_deg, Point3, Vec3, BIG_DOUBLE, EFF_ZERO, PI};
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::nurbs::certificate::{on_circle, OnCircle};
use crate::nurbs::knots::Side;
use crate::query::brep::{BrepFaceServices, FaceCaches};
use crate::query::face::p1::{point_3d_classify, Point3dClassifyOptions};
use crate::surface::offset_surface::OffsetSurface;
use crate::surface::surface::p2::SurfaceKind;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::topology::brep_cache::CacheObject;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::{edge, vertex, Brep, EdgeId, EdgeuseId, FaceId, VertexId};

const OP: &str = "blend::blend_corner::end";

/// The fork's comment of a rail rolling over its face's tangent edge into an End at a
/// smooth vertex (`CalcEndCapEdges`).
pub const ROLLS_INTO_SMOOTH_END: &str = "Fillet Error: the round's contact line rolls over its face's tangent edge where the round ends at a smooth vertex (a rail rolling over into an end is not built): no radius builds it";

/// Not the fork's (tangency-labs/solidcore#2864): the comment of a round whose edge runs on
/// across a seam's vertex into the rest of the same curve, not blended.
pub const RUNS_ON_ACROSS_SEAM: &str = "Fillet Error: the round's edge runs on across a seam's vertex into the rest of the same curve between the same two faces, which is not blended, and a round does not end at a seam: blend that edge with it";

/// Not the fork's (#3465): the comment of an End on its end face whose end rib fails where a
/// rail runs past its side edge onto the face the end face runs on into tangentially.
pub const END_RUNS_ON_PAST_END_FACE: &str = "Fillet Error: the blend's contact line runs past the end of its end face's edge, where the end face runs on smoothly into the next face, and an end across both faces is not built yet";

/// The fork's comment of an End at a smooth vertex whose cap face fails
/// (`CreateEndPatchOfEnd`).
pub const SMOOTH_END_CAP_FAILED: &str =
    "Fillet Corner Error: the cap of a round ending at a smooth vertex";

/// What [`calc_end_edge_geom`] made of an End's edges.
#[derive(Debug, Clone, PartialEq)]
pub enum EndEdges {
    /// The End's edges are built (or left open, noted), for `CalcCornerEdgeGeom`.
    Built,
    /// Not the fork's: the end rib was deleted where the end face runs on tangentially past
    /// the side edge's far end; the executive does a global merge (as WR-303's end rib).
    GlobalMerge,
    /// Not the fork's (tangency-labs/solidcraft#38477): the End's rail rolls over its face's
    /// tangent edge before the end face, and its end is not placed yet: the side edge it missed
    /// is curved, so there is no line past its end to place it on. The end rib waits for the
    /// rails' rollover, which finds that end, this fillet vertex, on the face beyond.
    AwaitsRollover(VertexId),
    /// The End is refused.
    Refused(EndRefusal),
}

impl EndEdges {
    /// [`EndEdges::Refused`] for a refusal, else [`EndEdges::Built`].
    #[must_use]
    pub fn of(refusal: Option<EndRefusal>) -> Self {
        refusal.map_or(Self::Built, Self::Refused)
    }
}

/// The rail's face F: the fillet's face (of `fil_faces`) that the side edge (of
/// `side_faces`) bounds.
fn rail_face(fil_faces: [FaceId; 2], side_faces: [FaceId; 2]) -> FaceId {
    if side_faces.contains(&fil_faces[0]) {
        fil_faces[0]
    } else {
        fil_faces[1]
    }
}

/// An End's refusal: the fork's `NoteError(SM_FILERR_NO_ROOM, comment)` and
/// `NoteFitRadius(fit, edge)` before its `SM_ERR`.
#[derive(Debug, Clone, PartialEq)]
pub struct EndRefusal {
    /// The reason noted.
    pub comment: String,
    /// The largest radius that builds (0: none).
    pub fit: f64,
    /// The blended edge the fit names.
    pub edge: Option<EdgeId>,
    /// The typed reason, where the refusal has one the executive notes with it (not the
    /// fork's): an application reads it to answer the refusal.
    pub reason: Option<crate::blend::fillet_executive::NoRoomReason>,
    /// Not the fork's: the face the round ends on, where that face is too narrow beside the
    /// blended edge for the round to end on it (SolidCraft #10971).
    pub narrow_end_face: Option<FaceId>,
}

/// The face of `eu`; [`edge_use_without_face`] without one.
fn face_of(target: &Brep, eu: EdgeuseId) -> Result<FaceId> {
    eu1::face(target, eu)?.ok_or_else(|| edge_use_without_face(OP, eu))
}

/// The radial edge use of `eu`; [`FilletSetUp::RadialEdgeUse`] at `eu` without one.
fn radial_of(target: &Brep, eu: EdgeuseId) -> Result<EdgeuseId> {
    eu1::radial(target, eu)?
        .ok_or_else(|| bad_setup(OP, FilletSetUp::RadialEdgeUse, Some(EntityRef::Edgeuse(eu))))
}

/// The face of the radial edge use of `eu`.
fn radial_face(target: &Brep, eu: EdgeuseId) -> Result<FaceId> {
    face_of(target, radial_of(target, eu)?)
}

/// The edge of `eu`; [`edge_use_without_edge`] without one.
fn edge_of(b: &Brep, eu: EdgeuseId) -> Result<EdgeId> {
    eu1::edge(b, eu)?.ok_or_else(|| edge_use_without_edge(OP, eu))
}

/// The curve of `e`; [`edge_without_curve`] without one.
fn curve_of(b: &Brep, e: EdgeId) -> Result<&Curve> {
    edge::curve(b, e)?.ok_or_else(|| edge_without_curve(OP, e))
}

/// The solver's edge use `index` (0 or 1); [`SolverFailure::SolverEdgeUseMissing`] without
/// it.
fn solver_edgeuse(fs: &FilletSolver, index: usize) -> Result<EdgeuseId> {
    fs.edgeuse(index)?
        .ok_or_else(|| solver_input(OP, SolverFailure::SolverEdgeUseMissing { index }, None))
}

/// The solver's offset surface `index` (0 or 1); [`FilletSetUp::SolverOffsetSurface`]
/// without it.
fn solver_surface(fs: &FilletSolver, index: usize) -> Result<&OffsetSurfaceSlot> {
    fs.surface(index)?
        .ok_or_else(|| bad_setup(OP, FilletSetUp::SolverOffsetSurface, None))
}

/// The corner's vertex, the caller's ([`BlendFailure::NoVertexGiven`] without one).
fn corner_vertex(corner: &FilletCorner) -> Result<VertexId> {
    corner
        .vertex
        .ok_or_else(|| SolidError::blend(OP, BlendFailure::NoVertexGiven))
}

/// The corner has no filleted (blended) edge use: the caller's input,
/// [`CornerInput::FilletedEdgeUsesNotGiven`].
fn filleted_eus_not_given(corner: &FilletCorner) -> SolidError {
    bad_input(
        OP,
        CornerInput::FilletedEdgeUsesNotGiven { kind: corner.kind },
        None,
    )
}

/// The fillet vertex `fv`, classified to an edge use, names no edge use:
/// [`FilletSetUp::PointClassEdgeUse`] at `fv`.
fn not_on_side_edge_use(fv: VertexId) -> SolidError {
    bad_setup(
        OP,
        FilletSetUp::PointClassEdgeUse,
        Some(EntityRef::Vertex(fv)),
    )
}

/// The caller's side edge `side_edge` has no vertex at its far end from the corner's vertex:
/// [`CornerInput::EdgeWithoutVertex`] at the edge.
fn edge_without_vertex(side_edge: EdgeId) -> SolidError {
    bad_input(
        OP,
        CornerInput::EdgeWithoutVertex,
        Some(EntityRef::Edge(side_edge)),
    )
}

/// The two vertices of the pseudo-B-rep's fillet edge `fe`; [`FilletSetUp::EdgeVertices`]
/// at `fe` without them.
fn edge_ends(pseudo: &FilletBrep, fe: EdgeId) -> Result<(VertexId, VertexId)> {
    let no_ends = || bad_setup(OP, FilletSetUp::EdgeVertices, Some(EntityRef::Edge(fe)));
    let start = edge::vertex(pseudo.brep(), fe)?.ok_or_else(no_ends)?;
    let end = edge::other_vertex(pseudo.brep(), fe, Some(start))?.ok_or_else(no_ends)?;
    Ok((start, end))
}

/// The End's first edge, its end rib; [`CornerInput::TopologyMismatch`] (status
/// `SM_ERR_NULL_POINTER`) without one.
fn first_edge(corner: &FilletCorner) -> Result<EdgeId> {
    corner
        .edges
        .first()
        .copied()
        .ok_or_else(|| bad_input_with(OP, CornerInput::TopologyMismatch, None, SM_ERR_NULL_POINTER))
}

/// The solver of the pseudo-B-rep's rib `rib`: of its primary edge use's fillet geometry
/// ([`FilletSetUp::PrimaryEdgeUse`], [`CornerInput::EdgeUseWithoutFilletGeometry`],
/// [`SolverFailure::FilletGeomWithoutSolver`] where a link is not there).
fn rib_solver(pseudo: &FilletBrep, rib: EdgeId) -> Result<FilletSolverId> {
    let eu = eu1::primary_edgeuse(pseudo.brep(), rib)?
        .ok_or_else(|| bad_setup(OP, FilletSetUp::PrimaryEdgeUse, Some(EntityRef::Edge(rib))))?;
    let geom = pseudo.fillet_edgeuse(eu)?.fillet_geom().ok_or_else(|| {
        bad_input(
            OP,
            CornerInput::EdgeUseWithoutFilletGeometry,
            Some(EntityRef::Edgeuse(eu)),
        )
    })?;
    pseudo.geom(geom)?.fillet_solver().ok_or_else(|| {
        solver_input(
            OP,
            SolverFailure::FilletGeomWithoutSolver { fillet_geom: geom },
            None,
        )
    })
}

/// The original face of the pseudo-B-rep's fillet edge `fe`; [`FilletSetUp::OriginalFace`]
/// at `fe` without one.
fn original_face(pseudo: &FilletBrep, fe: EdgeId) -> Result<FaceId> {
    pseudo
        .fillet_edge(fe)?
        .original_face()
        .ok_or_else(|| bad_setup(OP, FilletSetUp::OriginalFace, Some(EntityRef::Edge(fe))))
}

/// The fork's `SmBlendCorner::EndAtSmoothVertex` (41a39ec): whether the blended edge (of
/// `fil_eu`) runs on at `vertex`, tangentially, into an edge of its convexity that is
/// not blended ([`continuing_edges`], the first one found). `all_eus` are the edge uses
/// round the vertex.
///
/// # Errors
/// Those of [`continuing_edges`].
pub fn end_at_smooth_vertex(
    k: &Kernel,
    target: &mut Brep,
    vertex: VertexId,
    fil_eu: EdgeuseId,
    all_eus: &[EdgeuseId],
    tan_tol_deg: f64,
    earlier_pass_faces: &[FaceId],
) -> Result<bool> {
    end_at_smooth_vertex_or_steep_end(
        k,
        target,
        vertex,
        fil_eu,
        all_eus,
        tan_tol_deg,
        earlier_pass_faces,
        SteepEnds::default(),
    )
}

/// Whether, and how, a blend may run on past a slight bend up a steep end face
/// (SolidCraft #41815, [`runs_up_a_steep_end`]).
#[derive(Clone, Copy, Debug, Default)]
pub struct SteepEnds<'a> {
    /// Whether it may. Not in the second try of a blend that ran up one and was refused.
    pub may: bool,
    /// The edges the same command blends in a later pass: this one does not run on past
    /// the vertex into them.
    pub later_pass_edges: &'a [EdgeId],
    /// The size of the blend, where it is one all along the edge.
    pub size: Option<SteepSize>,
    /// Told that a blend ran up one.
    pub taken: Option<&'a std::cell::Cell<bool>>,
}

/// What a blend is known by where it is one size all along its edge ([`SteepEnds::size`]).
#[derive(Clone, Copy, Debug)]
pub enum SteepSize {
    /// The radius of its ball.
    Ball(f64),
    /// How far from the edge it meets the faces, the farther of the two.
    Setback(f64),
}

/// [`end_at_smooth_vertex`], where the blend may also run up a steep end face past the vertex
/// as `steep` says (#41815).
///
/// # Errors
/// Those of [`continuing_edges`].
#[allow(clippy::too_many_arguments)]
pub fn end_at_smooth_vertex_or_steep_end(
    k: &Kernel,
    target: &mut Brep,
    vertex: VertexId,
    fil_eu: EdgeuseId,
    all_eus: &[EdgeuseId],
    tan_tol_deg: f64,
    earlier_pass_faces: &[FaceId],
    steep: SteepEnds<'_>,
) -> Result<bool> {
    let found = continuing_edges_inner(
        k,
        target,
        vertex,
        fil_eu,
        all_eus,
        tan_tol_deg,
        earlier_pass_faces,
        steep,
        true,
        true,
        true,
    )?;
    Ok(
        !found.is_empty()
            && !blend_face_closes_at(k, target, vertex, fil_eu, all_eus, tan_tol_deg)?,
    )
}

/// How far, in degrees, the edges at a smooth vertex may bend and still run on as one: the angle
/// two tangent curves are taken as tangent within ([`DEFAULT_ANGLE_TOL`]).
///
/// [`DEFAULT_ANGLE_TOL`]: crate::nurbs::crv_common::DEFAULT_ANGLE_TOL
const RUNS_ON_STRAIGHT_DEG: f64 = crate::nurbs::crv_common::DEFAULT_ANGLE_TOL;

/// Not the fork's (tangency-labs/solidcore#3497): whether `corner` is an End at a smooth vertex
/// ([`end_at_smooth_vertex`]) whose edge bends there: it runs on into the next edge within the
/// corner's tangency tolerance, but not straight on ([`RUNS_ON_STRAIGHT_DEG`]). Its blend is cut
/// square to its edge at the bend, which leaves the sliver the blend's own surface would still
/// take off past it.
///
/// # Errors
/// `SM_ERR_NULL_POINTER` without the corner's vertex or edge uses; those of
/// [`continuing_edges`] and of the edges' end tangents.
pub(crate) fn ends_square_at_a_bend(
    k: &Kernel,
    target: &mut Brep,
    corner: &FilletCorner,
) -> Result<bool> {
    if corner.blend.map(|b| b.end) != Some(super::BlendEnd::AtSmooth) {
        return Ok(false);
    }
    let fil_eu = corner
        .solver_eus
        .as_deref()
        .and_then(<[EdgeuseId]>::first)
        .copied()
        .ok_or_else(|| filleted_eus_not_given(corner))?;
    let all = corner
        .all_eus
        .as_ref()
        .ok_or_else(|| bad_input(OP, CornerInput::RingNotSet, None))?;
    let vertex = corner_vertex(corner)?;
    let tol = rad_to_deg(corner.tangency_tol_radians);
    // (a blend that runs up a steep end face doesn't end here: `corner` is one that stops)
    let steep = SteepEnds::default();
    let next = continuing_edges_inner(
        k,
        target,
        vertex,
        fil_eu,
        all,
        tol,
        &[],
        steep,
        false,
        true,
        true,
    )?;
    let fil_edge = edge_of(target, fil_eu)?;
    let Some(leave) = leaving_vertex(k, target, fil_edge, vertex)? else {
        return Ok(true);
    };
    for e in next {
        if let Some(on) = leaving_vertex(k, target, e, vertex)? {
            // the sine: the cosine of so small an angle is one
            let bend = leave.cross(on).length();
            if leave.dot(on) < 0.0 && bend <= det::sin(RUNS_ON_STRAIGHT_DEG * (PI / 180.0)) {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// Not the fork's: whether a face C of the blended edge (of `fil_eu`) closes to a point at
/// `vertex` before an end face E: another of C's edges, sharp and of the blend's
/// convexity, leaves `vertex` along the blended edge, within `tan_tol_deg`, and its face
/// beyond, E, meets the blend's other face along an edge at `vertex` too (a chamfer
/// narrowing to nothing where its top edge runs tangent into a cone's circle, E the cone).
/// No rail on C reaches the plane through `vertex` square to the edge, whatever the radius:
/// it crosses onto E first, and the End is on E. Without such an E (a ball's rim that
/// touches the face beyond at a point, #2175) the End stays at the smooth vertex.
///
/// Nor does C close where that other edge leaves `vertex` tangent to the blended edge and bends
/// away from C ([`face_goes_round_vertex`]): C's corner there is a whole turn, not nothing.
///
/// # Errors
/// `SM_ERR_NULL_POINTER` for an edge use without face, radial or edge; those of the tangency
/// and convexity tests.
fn blend_face_closes_at(
    k: &Kernel,
    target: &mut Brep,
    vertex: VertexId,
    fil_eu: EdgeuseId,
    all_eus: &[EdgeuseId],
    tan_tol_deg: f64,
) -> Result<bool> {
    let fil_edge = edge_of(target, fil_eu)?;
    let fil_faces = [face_of(target, fil_eu)?, radial_face(target, fil_eu)?];
    let Some(along) = leaving_vertex(k, target, fil_edge, vertex)? else {
        return Ok(false);
    };
    let cos_tol = det::cos(tan_tol_deg * (PI / 180.0));
    for &eu in all_eus {
        let other = edge_of(target, eu)?;
        if other == fil_edge
            || edge::start_vertex(target, other)? == edge::end_vertex(target, other)?
        {
            continue;
        }
        // C, the face that closes, and E, the face beyond the edge
        let [f0, f1] = [face_of(target, eu)?, radial_face(target, eu)?];
        let (closing, beyond) = match (fil_faces.contains(&f0), fil_faces.contains(&f1)) {
            (true, false) => (f0, f1),
            (false, true) => (f1, f0),
            _ => continue,
        };
        let Some(leave) = leaving_vertex(k, target, other, vertex)? else {
            continue;
        };
        if leave.dot(along) <= cos_tol
            || check_tangential_edgeuse_at_vertex(k, target, eu, vertex, tan_tol_deg)?
            || !same_convexity_edges_round_vertex(k, target, fil_eu, other)?
        {
            continue;
        }
        // E is the End's end face: it meets the blend's other face at the vertex too
        let open = if fil_faces[0] == closing {
            fil_faces[1]
        } else {
            fil_faces[0]
        };
        for &side in all_eus {
            let side_faces = [face_of(target, side)?, radial_face(target, side)?];
            if side_faces.contains(&open) && side_faces.contains(&beyond) {
                if face_goes_round_vertex(k, target, fil_eu, closing, other, vertex)? {
                    break;
                }
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Not the fork's: whether the face `c` of the blended edge (of `fil_eu`) goes all the way round
/// `vertex` between that edge and its edge `other`, which leaves `vertex` along the blended edge
/// too (the caller's test). The two leave a sliver between them, and `c` is either that sliver,
/// closing to a point at `vertex`, or all but it. Where the two touch at `vertex`, the side
/// `other` bends to tells which: away from `c`, the sliver is not `c`'s (a post that touches the
/// wall under a plate's edge along a line, the air between the two closing to a point: the
/// plate's top, `c`, lies on both sides of the blended edge continued). The rail on `c` then
/// passes `vertex` at its own distance, and the end face's edge turns back from there.
///
/// `other` stands off the blended edge, towards `c`, by `first x + second x^2` at the distance
/// `x` along it, to second order ([`touches_and_bends_away`]). `false` where the two leave
/// `vertex` at an angle the tolerance tells from none: `c` may close there between two edges
/// that part before they bend, and past a flat wall that leaves at an angle the End is on that
/// wall continued. `false` too where the second order does not decide (two edges that touch to a
/// higher one) or cannot be measured: `c` is then taken to close, as before.
///
/// # Errors
/// Those of the topology walks; a cancelled or unported evaluation.
fn face_goes_round_vertex(
    k: &Kernel,
    target: &mut Brep,
    fil_eu: EdgeuseId,
    c: FaceId,
    other: EdgeId,
    vertex: VertexId,
) -> Result<bool> {
    use crate::blend::run_out::leaving_bend;
    use crate::topology::edgeuse::p3::{evaluate_binormal, BinormalOptions};

    let fil_edge = edge_of(target, fil_eu)?;
    let on_c = if face_of(target, fil_eu)? == c {
        fil_eu
    } else {
        radial_of(target, fil_eu)?
    };
    let ivl = edge::interval(target, fil_edge)?;
    let t = if edge::start_vertex(target, fil_edge)? == Some(vertex) {
        ivl.min()
    } else {
        ivl.max()
    };
    // over the shorter of the two edges' chords from the vertex
    let at = vertex::point(target, vertex)?;
    let mut span = BIG_DOUBLE;
    for e in [fil_edge, other] {
        if let Some(far) = edge::other_vertex(target, e, Some(vertex))? {
            span = span.min(vertex::point(target, far)?.distance(at));
        }
    }
    let (Some(along), Some(leave)) = (
        leaving_vertex(k, target, fil_edge, vertex)?,
        leaving_vertex(k, target, other, vertex)?,
    ) else {
        return Ok(false);
    };
    let measured = evaluate_binormal(k, target, on_c, t, true, &BinormalOptions::default())
        .and_then(|into| {
            Ok((
                into.binormal,
                leaving_bend(k, target, fil_edge, vertex)?,
                leaving_bend(k, target, other, vertex)?,
            ))
        });
    let (into, own, others) = match measured {
        Ok((into, Some(own), Some(others))) => (into, own, others),
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Ok(_) | Err(_) => return Ok(false),
    };
    let tol = zone_tol3d(k, target.face(c)?.tolerance);
    let first = leave.dot(into) / leave.dot(along);
    let second = 0.5 * (others - own).dot(into);
    Ok(span < BIG_DOUBLE && touches_and_bends_away(first, second, span, tol))
}

/// Whether a curve that stands `first x + second x^2` off a line at the distance `x` along it
/// touches the line at 0, within `tol`, and bends to its negative side: it is more than `tol`
/// off on that side at `span`, by its second order, and its slope at 0 moves it across the line
/// by no more than `tol` before (or, run on back past 0, after) it turns: `first^2 / (4 second)`
/// at `x = -first / (2 second)`. `false` for values that are not numbers.
fn touches_and_bends_away(first: f64, second: f64, span: f64, tol: f64) -> bool {
    -second * span * span > tol && first * first <= -4.0 * second * tol
}

/// Classification of a 1-blend End corner by [`end_at_knife_overhang`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KnifeOverhang {
    /// The corner is a knife overhang with no transverse end face and its adjacent folded-back
    /// face clears the blend: close it with a planar cap at `vertex` ([`super::BlendEnd::Capped`]).
    Capped,
    /// Measured geometry shows this is not a knife-overhang End (for example, an open sheet
    /// with no material region, a transverse end face such as a square or bevelled edge, or a
    /// folded-back face on the blend's own side).
    NotApplicable,
    /// A candidate matched the topological checks, but a surface binormal or directional
    /// curvature evaluation failed so clearance could not be proved; kept distinct from
    /// [`Self::NotApplicable`] so callers decide explicitly whether to fall back.
    Unmeasurable,
}

/// Whether a 1-blend End at `vertex` has no transverse end face because the blended edge
/// `fil_eu` continues tangentially along one of its faces into an edge of the opposite
/// convexity while its other side edge at `vertex` is a knife edge whose adjacent face folds
/// back away from the blend (for example, a tab overhanging a rounded edge, #29842).
///
/// Design basis (planar end-cap termination following Vida, Martin & Varady 1994, "A survey of
/// blending methods that use parametric surfaces", CAD 26(5), and `MakeEndAtSmoothVertex` for
/// corners lacking a transverse end face): when `fil_eu` continues collinearly into an
/// opposite-convexity edge on `f_cont`, the face across `cont_eu` is tangent to `fil_eu` at
/// `vertex`, and when `knife_eu` on `f_knife` is a 0-degree knife edge (antiparallel face
/// normals `n_knife · n_across ≈ -1`), the face `f_across` is also tangent to `f_knife` at
/// `vertex`. Neither non-blend face rises across the blend's rail above `f_knife`, so an End on
/// an extended end face cannot intersect that rail. Comparing second-order normal curvatures
/// along the faces' inward binormals (`delta = κ_across - κ_knife`, both projected onto
/// `f_knife`'s inward material normal `n_knife`) proves which side of `f_knife` `f_across`
/// separates toward: `delta < 0` is a 0-degree air wedge (cleared by a convex blend that
/// removes material on `+n_knife`), and `delta > 0` is a 0-degree solid wedge (cleared by a
/// concave blend that adds material on `-n_knife`). In either cleared case, a planar cap
/// through `vertex` ([`super::BlendEnd::Capped`]) closes the blend cleanly along `knife_eu`.
///
/// # Errors
/// `SM_ERR_NULL_POINTER` for missing edge/face topology; cancellations, fuel exhaustion and
/// `Unported` errors propagate. Non-fatal evaluation failures during the curvature probe return
/// `Ok(KnifeOverhang::Unmeasurable)` rather than collapsing into `NotApplicable`.
#[allow(clippy::too_many_lines)]
pub fn end_at_knife_overhang(
    k: &Kernel,
    target: &mut Brep,
    vertex: VertexId,
    fil_eu: EdgeuseId,
    all_eus: &[EdgeuseId],
    tan_tol_deg: f64,
    earlier_pass_faces: &[FaceId],
) -> Result<KnifeOverhang> {
    use crate::topology::edgeuse::p3 as eu3;

    let total = all_eus.len();
    if total < 3 {
        return Ok(KnifeOverhang::NotApplicable);
    }
    let Some(idx) = all_eus.iter().position(|&eu| eu == fil_eu) else {
        return Ok(KnifeOverhang::NotApplicable);
    };
    let prev_idx = if idx == 0 { total - 1 } else { idx - 1 };
    let next_idx = if idx + 1 == total { 0 } else { idx + 1 };
    let (Some(&prev_eu), Some(&next_eu)) = (all_eus.get(prev_idx), all_eus.get(next_idx)) else {
        return Ok(KnifeOverhang::NotApplicable);
    };
    let sides = [prev_eu, next_eu];
    if sides[0] == sides[1] {
        return Ok(KnifeOverhang::NotApplicable);
    }
    let fil_edge = edge_of(target, fil_eu)?;
    if edge::is_closed(target, fil_edge)? || !edge::is_manifold(target, fil_edge)? {
        return Ok(KnifeOverhang::NotApplicable);
    }
    // Open sheets have no non-void material region; only solid edges can bound a material/air
    // knife wedge.
    let mut fil_has_material = false;
    for eu in edge::edgeuses(target, fil_edge, None, None)? {
        if let Some(shell) = eu1::shell(target, eu)? {
            if let Some(region) = eu1::shell_region(target, shell)? {
                if target.region(region)?.is_void() == 0 {
                    fil_has_material = true;
                    break;
                }
            }
        }
    }
    if !fil_has_material {
        return Ok(KnifeOverhang::NotApplicable);
    }
    let tan_tol_rad = tan_tol_deg * (PI / 180.0);
    if crate::blend::fillet_solver::p5::is_knife_edge(k, target, fil_edge, tan_tol_rad)? {
        return Ok(KnifeOverhang::NotApplicable);
    }
    let Some(leave_fil) = leaving_vertex(k, target, fil_edge, vertex)? else {
        return Ok(KnifeOverhang::NotApplicable);
    };
    let fil_faces = [face_of(target, fil_eu)?, radial_face(target, fil_eu)?];
    let cos_tol = det::cos(tan_tol_rad);
    let mut unmeasurable = false;

    for (cont_eu, knife_eu) in [(sides[0], sides[1]), (sides[1], sides[0])] {
        let cont_edge = edge_of(target, cont_eu)?;
        let knife_edge = edge_of(target, knife_eu)?;
        if cont_edge == fil_edge
            || knife_edge == fil_edge
            || cont_edge == knife_edge
            || edge::is_closed(target, cont_edge)?
            || edge::is_closed(target, knife_edge)?
            || !edge::is_manifold(target, cont_edge)?
            || !edge::is_manifold(target, knife_edge)?
        {
            continue;
        }
        let cont_faces = [face_of(target, cont_eu)?, radial_face(target, cont_eu)?];
        let knife_faces = [face_of(target, knife_eu)?, radial_face(target, knife_eu)?];
        if cont_faces.iter().any(|f| earlier_pass_faces.contains(f))
            || knife_faces.iter().any(|f| earlier_pass_faces.contains(f))
        {
            continue;
        }
        // `cont_eu` and `knife_eu` must lie on the two distinct faces of `fil_eu`.
        let Some(&f_cont) = fil_faces.iter().find(|f| cont_faces.contains(f)) else {
            continue;
        };
        let Some(&f_knife) = fil_faces
            .iter()
            .find(|&&f| f != f_cont && knife_faces.contains(&f))
        else {
            continue;
        };
        // Continuing edge: sharp, collinearly opposite to `fil_eu`, opposite convexity.
        if check_tangential_edgeuse_at_vertex(k, target, cont_eu, vertex, tan_tol_deg)? {
            continue;
        }
        let Some(leave_cont) = leaving_vertex(k, target, cont_edge, vertex)? else {
            continue;
        };
        if leave_fil.dot(leave_cont) >= -cos_tol {
            continue;
        }
        if same_convexity_edges_round_vertex(k, target, fil_eu, cont_edge)? {
            continue;
        }
        // Knife edge: leaves across `fil_eu` (not a collinear cusp), and its two faces have
        // antiparallel normals at `vertex`.
        let Some(leave_knife) = leaving_vertex(k, target, knife_edge, vertex)? else {
            continue;
        };
        if leave_fil.dot(leave_knife).abs() >= cos_tol {
            continue;
        }
        // Find the material-side edge use of `knife_edge` on `f_knife` so its face normal
        // points into the solid.
        let mut mat_knife_eu = None;
        for eu in edge::edgeuses(target, knife_edge, None, None)? {
            if eu1::face(target, eu)? != Some(f_knife) {
                continue;
            }
            let Some(shell) = eu1::shell(target, eu)? else {
                continue;
            };
            let Some(region) = eu1::shell_region(target, shell)? else {
                continue;
            };
            if target.region(region)?.is_void() == 0 {
                mat_knife_eu = Some(eu);
                break;
            }
        }
        let Some(eu_knife) = mat_knife_eu else {
            continue;
        };
        let eu_across = radial_of(target, eu_knife)?;
        let ivl = edge::interval(target, knife_edge)?;
        let t = if edge::start_vertex(target, knife_edge)? == Some(vertex) {
            ivl.min()
        } else if edge::end_vertex(target, knife_edge)? == Some(vertex) {
            ivl.max()
        } else {
            continue;
        };
        let opts = eu3::BinormalOptions {
            want_uv_vector: true,
        };
        let ev_knife = match eu3::evaluate_binormal_uv(k, target, eu_knife, t, false, &opts) {
            Ok(ev) => ev,
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => {
                unmeasurable = true;
                continue;
            }
        };
        let ev_across = match eu3::evaluate_binormal_uv(k, target, eu_across, t, false, &opts) {
            Ok(ev) => ev,
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => {
                unmeasurable = true;
                continue;
            }
        };
        let n_knife = ev_knife.eval.face_normal;
        let n_across = ev_across.eval.face_normal;
        if !(n_knife.dot(n_across) < 0.0 && n_knife.is_parallel_to(n_across, tan_tol_deg)) {
            continue;
        }
        // Check which side of `f_knife` the adjacent face curves toward: for a convex blend
        // (removing solid on the `+n_knife` side), `f_across` must fold away into air
        // (`delta < 0` in `n_knife`); for a concave blend (adding material on the `-n_knife`
        // side), `f_across` must fold into solid (`delta > 0`).
        let (Some(uv_dir_k), Some(uv_dir_a)) = (ev_knife.uv_vector, ev_across.uv_vector) else {
            unmeasurable = true;
            continue;
        };
        let f_across = face_of(target, eu_across)?;
        let (Some(s_knife), Some(s_across)) = (
            target.face(f_knife)?.surface.as_ref(),
            target.face(f_across)?.surface.as_ref(),
        ) else {
            unmeasurable = true;
            continue;
        };
        let dk =
            match s_knife.evaluate_directional_derivs(k, ev_knife.eval.uv, uv_dir_k, 2, true, true)
            {
                Ok(d) => d,
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                Err(_) => {
                    unmeasurable = true;
                    continue;
                }
            };
        let da = match s_across.evaluate_directional_derivs(
            k,
            ev_across.eval.uv,
            uv_dir_a,
            2,
            true,
            true,
        ) {
            Ok(d) => d,
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(_) => {
                unmeasurable = true;
                continue;
            }
        };
        let (Some(dk1), Some(dk2), Some(da1), Some(da2)) =
            (dk.get(1), dk.get(2), da.get(1), da.get(2))
        else {
            unmeasurable = true;
            continue;
        };
        let (sk, sa) = (dk1.dot(*dk1), da1.dot(*da1));
        if sk < EFF_ZERO || sa < EFF_ZERO {
            unmeasurable = true;
            continue;
        }
        let fillet_concave = is_concave_edge(k, target, fil_edge)?;
        let kappa_knife = n_knife.dot(*dk2) / sk;
        let kappa_across = n_knife.dot(*da2) / sa;
        let delta = kappa_across - kappa_knife;
        let tol_kappa = EFF_ZERO * (1.0 + kappa_knife.abs() + kappa_across.abs());
        let clears_blend = if fillet_concave {
            delta > tol_kappa
        } else {
            delta < -tol_kappa
        };
        if clears_blend {
            return Ok(KnifeOverhang::Capped);
        }
    }
    Ok(if unmeasurable {
        KnifeOverhang::Unmeasurable
    } else {
        KnifeOverhang::NotApplicable
    })
}

/// The edges of `all_eus` (edge uses of the edges round `vertex`) that the edge of `fil_eu`
/// runs on into at `vertex`, tangentially, each of its convexity (the fork's
/// `EndAtSmoothVertex`'s test, 41a39ec; `first`: only the first found). Such an edge runs
/// on along one of the edge's faces and leaves the vertex opposite to it, within
/// `tan_tol_deg` (two edges leaving it the same way meet in a cusp, a knife edge's tip,
/// which nothing continues).
///
/// An edge whose faces meet tangentially (a flat side running onto a round end) has no
/// convexity and is no such edge: the End on the end face takes the vertex (the fork's
/// a763ac1, smlib#130). Nor is an edge of a face in `earlier_pass_faces`, the faces an
/// earlier pass of the same blend made (`cpExec->IsEarlierPassFace`, the fork's 9822462):
/// the two rounds meet as one blend's corner, never with an End and its cap between them.
///
/// Not the fork's (tangency-labs/solidcore#2656): nor is an edge into which the blend, run on
/// past the vertex, runs out of the part (`run_on_leaves_the_part`: the edge turns into
/// their shared face away from the blended edge continued, as an earlier round's end arc
/// does). There the End on the end face runs the blend on, as before smlib#124, instead of
/// capping it with a face square to the blends at the vertex. `run_out` asks for that test:
/// the End's question; without it, the edges the blended edge continues into tangentially,
/// whether or not a blend run on would stay in the part (a tangent chain's).
///
/// # Errors
/// `SM_ERR_NULL_POINTER` for an edge use without face, radial or edge; those of the
/// convexity test.
#[allow(clippy::too_many_arguments)] // the fork's test, with what it is asked for
pub fn continuing_edges(
    k: &Kernel,
    target: &mut Brep,
    vertex: VertexId,
    fil_eu: EdgeuseId,
    all_eus: &[EdgeuseId],
    tan_tol_deg: f64,
    earlier_pass_faces: &[FaceId],
    first: bool,
    run_out: bool,
) -> Result<Vec<EdgeId>> {
    continuing_edges_inner(
        k,
        target,
        vertex,
        fil_eu,
        all_eus,
        tan_tol_deg,
        earlier_pass_faces,
        SteepEnds::default(),
        first,
        run_out,
        false,
    )
}

#[allow(clippy::too_many_arguments)]
fn continuing_edges_inner(
    k: &Kernel,
    target: &mut Brep,
    vertex: VertexId,
    fil_eu: EdgeuseId,
    all_eus: &[EdgeuseId],
    tan_tol_deg: f64,
    earlier_pass_faces: &[FaceId],
    steep: SteepEnds<'_>,
    first: bool,
    run_out: bool,
    include_smooth_faces: bool,
) -> Result<Vec<EdgeId>> {
    let mut found = Vec::new();
    let fil_edge = edge_of(target, fil_eu)?;
    let fil_faces = [face_of(target, fil_eu)?, radial_face(target, fil_eu)?];
    // When deciding whether to cap at a smooth vertex (`end_at_smooth_vertex`), also recognize
    // an edge between two faces that smoothly continue both sides of `fil_eu` across tangential
    // edges at `vertex` (such as a mitre edge between two earlier rim rounds meeting a pocket's
    // vertical corner, #33409). Tangent-chain callers keep `include_smooth_faces = false` so
    // tangent propagation never climbs an earlier blend's mitre seam.
    let mut smooth_cont: [Vec<FaceId>; 2] = [Vec::new(), Vec::new()];
    if include_smooth_faces {
        for &t_eu in all_eus {
            let t_edge = edge_of(target, t_eu)?;
            if t_edge == fil_edge {
                continue;
            }
            if !check_tangential_edgeuse_at_vertex(k, target, t_eu, vertex, tan_tol_deg)? {
                continue;
            }
            let [tf0, tf1] = [face_of(target, t_eu)?, radial_face(target, t_eu)?];
            for (f, cont) in fil_faces.into_iter().zip(&mut smooth_cont) {
                if tf0 == f && tf1 != f && !cont.contains(&tf1) {
                    cont.push(tf1);
                } else if tf1 == f && tf0 != f && !cont.contains(&tf0) {
                    cont.push(tf0);
                }
            }
        }
    }
    for &eu in all_eus {
        let other = edge_of(target, eu)?;
        if other == fil_edge || found.contains(&other) {
            continue;
        }
        // an edge whose faces meet tangentially (a flat side running onto a round end) has
        // no convexity: it is no edge of a tangent chain, and the End on the end face takes
        // the vertex (the fork's a763ac1)
        if check_tangential_edgeuse_at_vertex(k, target, eu, vertex, tan_tol_deg)? {
            continue;
        }
        // the edge running on along one of the blended edge's faces (or between faces smoothly
        // continuing both of the blended edge's faces across tangential edges at `vertex`)
        let faces = [face_of(target, eu)?, radial_face(target, eu)?];
        // an edge of a round an earlier pass of this blend made (the rounds that overflow
        // go first) is the other round of one blend: the two meet as the corner of both,
        // as when they go together, never with an End and its cap between them (the
        // fork's 9822462)
        if faces.iter().any(|f| earlier_pass_faces.contains(f)) {
            continue;
        }
        let along_its_face = faces.iter().any(|f| fil_faces.contains(f))
            || (smooth_cont[0].contains(&faces[0]) && smooth_cont[1].contains(&faces[1]))
            || (smooth_cont[0].contains(&faces[1]) && smooth_cont[1].contains(&faces[0]));
        // the other edge leaves the vertex opposite to the blended edge (it runs on;
        // leaving the same way, the two edges meet in a cusp, a knife edge's tip, which
        // nothing continues)
        let mut leave = [Vec3::ZERO, Vec3::ZERO];
        let mut leaves = true;
        for (ee, e) in [fil_edge, other].into_iter().enumerate() {
            if !leaves {
                break;
            }
            if edge::start_vertex(target, e)? == edge::end_vertex(target, e)? {
                leaves = false;
                continue;
            }
            let at_start = edge::start_vertex(target, e)? == Some(vertex);
            let Ok(tangent) = edge::end_tangent(k, target, e, at_start) else {
                leaves = false;
                continue;
            };
            let Ok(mut tangent) = tangent.unitize() else {
                leaves = false;
                continue;
            };
            if !at_start {
                tangent = -tangent;
            }
            if let Some(slot) = leave.get_mut(ee) {
                *slot = tangent;
            }
        }
        let [leave0, leave1] = leave;
        if along_its_face
            && leaves
            && leave0.dot(leave1) < -det::cos(tan_tol_deg * (PI / 180.0))
            && same_convexity_edges_round_vertex(k, target, fil_eu, other)?
            && !(run_out && run_on_leaves_the_part(k, target, vertex, fil_eu, eu, leave0, steep)?)
        {
            found.push(other);
            if first {
                break;
            }
        }
    }
    Ok(found)
}

/// Whether the blend of the edge of `fil_eu`, run on past `vertex` along the edge of
/// `other_eu` that continues it there tangentially, runs out of the part, so the blend ends
/// there by running on (the End on the end face) and needs no cap (tangency-labs/solidcore#2656;
/// not the fork's).
///
/// The two edges E (blended) and E' (continuing) share a face A, and leave the vertex V
/// opposite to each other, within the corner's tangency tolerance of one tangent. The blend
/// run on past V keeps its section, the
/// corner between A and E's other face continued; the part there is bounded on A by E'.
/// Where E' turns into A away from E continued (towards the blend's side of E: the rail on A
/// lies that way), the part falls away from the blend run on, which takes off (or, concave,
/// fills) what is left of its corner and runs out of the part: an edge running on into an
/// earlier round's end arc, or into a round between two faces of a corner. Otherwise the
/// blend run on would go on along E', and the End at the smooth vertex caps it: E' straight
/// past a curved E (a rounded corner arc running on into a straight side,
/// tangency-labs/solidcore#2176), E' along E continued, or one face round V (#453's rim).
///
/// The two curves are compared in A's binormal `d` into A at V (unit, square to the edge),
/// each as its height `c1 x + c2 x^2 + c3 x^3` along `d` over the distance `x` past V along
/// E's tangent, from its derivatives at V (E's run on past V; E's `c1` is zero, `d` being
/// square to it), over the shorter of the two edges' chords from V, against A's zone
/// tolerance.
///
/// First the bend. E' leaving V on the far side of E continued from the blend (its `c1`
/// below E's) runs under E continued until their curvatures bring it back, if they do
/// ([`depth_under_edge_continued`]). Where that is deeper than the tolerance, the part
/// stands across the blend run on from V on, which cannot run out through it, whatever E'
/// does farther along, and the cap stays: an arc meeting a circle a few degrees off
/// tangent, where the circle crosses the arc continued a second time past V. A bend the
/// other way, or one that takes E' no deeper than the tolerance, decides nothing.
///
/// Then the turn, at the chord's end. Where the second orders' difference
/// there exceeds both third orders, it decides: E' turns away where its height exceeds E's
/// continued. Otherwise the curvatures nearly agree (an edge of a curvature-continuous round,
/// which leaves its face with little curvature and turns as it goes), and E' turns away only
/// where its own third order does: E's says how E turns into itself, away from V, not past it.
///
/// Where an edge's curve cannot give the derivatives at V (a tangent field, a composite, a
/// short evaluation), the run-on is undecided and the cap stays, as in the other undecided
/// cases (tangency-labs/solidcore#2679).
///
/// # Errors
/// [`SolidError::Cancelled`] when the kernel's token is cancelled; `SM_ERR_NULL_POINTER`
/// for an edge use without face, radial or edge, or an edge without curve; those of the
/// binormal and the curve evaluations (their cancels and unported calls included).
fn run_on_leaves_the_part(
    k: &Kernel,
    target: &mut Brep,
    vertex: VertexId,
    fil_eu: EdgeuseId,
    other_eu: EdgeuseId,
    leave: Vec3,
    steep: SteepEnds<'_>,
) -> Result<bool> {
    use crate::curve::curve::CurveKind;
    use crate::topology::edgeuse::p3::{evaluate_binormal, BinormalOptions};
    k.check_cancelled(OP)?;
    let fil_radial = radial_of(target, fil_eu)?;
    let other_radial = radial_of(target, other_eu)?;
    let fil_faces = [face_of(target, fil_eu)?, face_of(target, fil_radial)?];
    let other_faces = [face_of(target, other_eu)?, face_of(target, other_radial)?];
    // one face round the vertex: the blend run on would follow the edge
    if fil_faces.iter().all(|f| other_faces.contains(f)) {
        return Ok(false);
    }
    // E's use on the shared face A, or both uses when `other_eu` runs between smooth
    // continuations of both of E's faces (#33409).
    let check_eus: &[EdgeuseId] = if other_faces.contains(&fil_faces[0]) {
        std::slice::from_ref(&fil_eu)
    } else if other_faces.contains(&fil_faces[1]) {
        std::slice::from_ref(&fil_radial)
    } else {
        &[fil_eu, fil_radial]
    };
    let fil_edge = edge_of(target, fil_eu)?;
    let other_edge = edge_of(target, other_eu)?;
    let at_start = |target: &Brep, e: EdgeId| -> Result<bool> {
        Ok(edge::start_vertex(target, e)? == Some(vertex))
    };
    let param_at = |target: &Brep, e: EdgeId| -> Result<f64> {
        let ivl = edge::interval(target, e)?;
        Ok(if at_start(target, e)? {
            ivl.min()
        } else {
            ivl.max()
        })
    };
    // A curve that cannot give the derivatives the comparison needs leaves the run-on
    // undecided, and the cap stays (tangency-labs/solidcore#2679): a tangent field, whose
    // values are cross tangents rather than points and which differentiates only once
    // (`SmTangentField::Evaluate`'s SM_ERR past the first derivative), and a composite,
    // which evaluates only through its segments (`Curve::evaluate`'s SM_ERR). Every other
    // failure of the evaluations below (a cancel, an unported call) is the caller's.
    for e in [fil_edge, other_edge] {
        let c = curve_of(target, e)?;
        if matches!(
            c.kind(),
            CurveKind::TangentField(_) | CurveKind::Composite(_)
        ) {
            return Ok(false);
        }
    }
    // over the shorter of the two edges' chords from V
    let at = vertex::point(target, vertex)?;
    let mut span = BIG_DOUBLE;
    for e in [fil_edge, other_edge] {
        if let Some(far) = edge::other_vertex(target, e, Some(vertex))? {
            span = span.min(vertex::point(target, far)?.distance(at));
        }
    }
    if !(span > 0.0 && span < BIG_DOUBLE) {
        return Ok(false);
    }
    let options = BinormalOptions::default();
    let t_fil = param_at(target, fil_edge)?;
    // past V, along the continuing edge
    let along = -leave;
    for &eu_a in check_eus {
        let on_a = evaluate_binormal(k, target, eu_a, t_fil, true, &options)?;
        let Ok(d) = on_a.binormal.unitize() else {
            return Ok(false);
        };
        // (c1, c2, c3) of an edge's curve at V, its parameter turned to run past V along `along`:
        // the height h over the distance x, both functions of the parameter, differentiated
        // by x
        let heights = |target: &Brep, e: EdgeId| -> Result<Option<(f64, f64, f64)>> {
            let start = at_start(target, e)?;
            let c = curve_of(target, e)?;
            let ds = c.evaluate(k, param_at(target, e)?, 3, !start, true)?;
            // a kind that returns fewer derivatives than asked: undecided, the cap stays
            let (Some(&d1), Some(&d2), Some(&d3)) = (ds.get(1), ds.get(2), ds.get(3)) else {
                return Ok(None);
            };
            let (mut d1, mut d3) = (d1, d3);
            if d1.dot(along) < 0.0 {
                d1 = -d1;
                d3 = -d3;
            }
            let x1 = d1.dot(along);
            if x1 <= 0.0 {
                return Ok(None);
            }
            let (x2, x3) = (d2.dot(along), d3.dot(along));
            let (h1, h2, h3) = (d1.dot(d), d2.dot(d), d3.dot(d));
            let c1 = h1 / x1;
            // h'' x' - h' x'', the second derivative by x times x'^3
            let turn = h2 * x1 - h1 * x2;
            let c2 = turn / (2.0 * x1 * x1 * x1);
            let c3 = ((h3 * x1 - h1 * x3) * x1 - 3.0 * x2 * turn) / (6.0 * x1 * x1 * x1 * x1 * x1);
            Ok(Some((c1, c2, c3)))
        };
        let (Some((e1, e2, e3)), Some((o1, o2, o3))) =
            (heights(target, fil_edge)?, heights(target, other_edge)?)
        else {
            return Ok(false);
        };
        let tol = zone_tol3d(k, target.face(face_of(target, eu_a)?)?.tolerance);
        // the bend: the part stands across the blend run on from V on
        if depth_under_edge_continued(o1 - e1, o2 - e2, span) > tol {
            return Ok(false);
        }
        let first = (o1 - e1) * span;
        let second = (o2 - e2) * span * span;
        let third_bound = (o3.abs() + e3.abs()) * span * span * span;
        let straight = first > tol
            && e2.abs() * span * span <= tol
            && o2.abs() * span * span <= tol
            && third_bound <= tol;
        let leaves = if straight
            && runs_up_a_steep_end(
                k,
                target,
                vertex,
                [fil_eu, eu_a],
                other_edge,
                (o1 - e1, d),
                steep,
            )? {
            true
        } else if second.abs() > third_bound {
            second > tol
        } else {
            o3 * span * span * span > tol
        };
        if !leaves {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The least bend, in degrees, at which a blend runs on up an end face: under it a tangent
/// chain takes the next edge along, and a blend asked for without its chain stops there.
const LEAST_STEEP_BEND_DEG: f64 = crate::blend::round_chain::TANGENT_DEG;

/// (SolidCraft #41815) Whether the blend of a straight edge E runs on past its end V where the
/// next edge E' of the face A, straight too, bends into A by the slope `bend`: an end face that
/// caps E, but so steep that E and E' are within the corner's tangency tolerance of one line. The
/// blend leaves the part right from V then, and fades out along E'. `d` points into A at V, square
/// to E; `eus` are the uses of E blended and on A.
///
/// Not under [`LEAST_STEEP_BEND_DEG`], and not into an edge that the same command blends in
/// another pass: its blend and this one meet at V. Nor on a concave edge, at a vertex of more than
/// three edges, or where the outline of A comes back out before the blend has left it
/// ([`outline_comes_back`]).
///
/// # Errors
/// The evaluations', the topology walks' and the convexity tests'. An edge that bounds no
/// material (a sheet's) has no end face to run up: no error.
fn runs_up_a_steep_end(
    k: &Kernel,
    target: &mut Brep,
    vertex: VertexId,
    [fil_eu, eu_a]: [EdgeuseId; 2],
    other_edge: EdgeId,
    (bend, d): (f64, Vec3),
    steep: SteepEnds<'_>,
) -> Result<bool> {
    if !steep.may
        || steep.later_pass_edges.contains(&other_edge)
        || bend < det::tan(LEAST_STEEP_BEND_DEG * (PI / 180.0))
        || vertex::edges(target, vertex, None)?.len() != 3
    {
        return Ok(false);
    }
    let fil_edge = edge_of(target, fil_eu)?;
    let face_a = face_of(target, eu_a)?;
    if concave_beside_material(k, target, fil_edge)? != Some(false)
        || !edge::faces(target, other_edge, None)?.contains(&face_a)
    {
        return Ok(false);
    }
    let reach = match steep.size {
        Some(SteepSize::Ball(r)) => blend_reach(k, target, vertex, fil_eu, r)?,
        Some(SteepSize::Setback(s)) => s,
        None => BIG_DOUBLE,
    };
    if outline_comes_back(
        k,
        target,
        vertex,
        [fil_edge, other_edge],
        face_a,
        (d, reach),
    )? {
        return Ok(false);
    }
    if let Some(taken) = steep.taken {
        taken.set(true);
    }
    Ok(true)
}

/// [`is_concave_edge`]; `None` for an edge that bounds no material.
///
/// # Errors
/// Those of [`is_concave_edge`] but that one.
fn concave_beside_material(k: &Kernel, target: &mut Brep, e: EdgeId) -> Result<Option<bool>> {
    match is_concave_edge(k, target, e) {
        Ok(concave) => Ok(Some(concave)),
        Err(SolidError::Failed(f))
            if matches!(
                f.reason,
                Reason::Blend(BlendFailure::Solver(
                    SolverFailure::EdgeBoundsNoMaterial { .. }
                ))
            ) =>
        {
            Ok(None)
        }
        Err(e) => Err(e),
    }
}

/// How far from the edge of `fil_eu` the blend of the ball `radius` meets its two faces, both read
/// as flat at `vertex`: `r tan(φ / 2)` for normals `φ` apart.
///
/// # Errors
/// The evaluations'; `SM_ERR_NULL_POINTER` for an edge use without radial or edge.
fn blend_reach(
    k: &Kernel,
    target: &mut Brep,
    vertex: VertexId,
    fil_eu: EdgeuseId,
    radius: f64,
) -> Result<f64> {
    use crate::topology::edgeuse::p3::{evaluate_binormal, BinormalOptions};
    let e = edge_of(target, fil_eu)?;
    let ivl = edge::interval(target, e)?;
    let t = if edge::start_vertex(target, e)? == Some(vertex) {
        ivl.min()
    } else {
        ivl.max()
    };
    let options = BinormalOptions::default();
    let radial = radial_of(target, fil_eu)?;
    let n0 = evaluate_binormal(k, target, fil_eu, t, false, &options)?.face_normal;
    let n1 = evaluate_binormal(k, target, radial, t, false, &options)?.face_normal;
    let apart = det::atan2(n0.cross(n1).length(), n0.dot(n1));
    Ok(radius * det::tan(0.5 * apart))
}

/// Whether the outline of the face A, followed from `vertex` along `other_edge`, turns back out
/// towards the blended edge continued, or meets a wall standing on A, before it is `reach` into A: a
/// boss on the side of the part, which the blend run on would cut into, or run against. A hole
/// or a notch in its way turns the outline in, and out again only at its far end. `d` points into A at
/// `vertex`, square to the blended edge. Where the outline cannot be followed, `true`.
///
/// # Errors
/// The topology walks' and the convexity test's.
fn outline_comes_back(
    k: &Kernel,
    target: &mut Brep,
    vertex: VertexId,
    [fil_edge, other_edge]: [EdgeId; 2],
    face_a: FaceId,
    (d, reach): (Vec3, f64),
) -> Result<bool> {
    let from = vertex::point(target, vertex)?;
    let tol = target.tolerance();
    let (mut side, mut at, mut depth) = (other_edge, vertex, 0.0);
    // whether `side` goes on smoothly from the edge before it: one that then comes back is a bulge
    let mut smooth = false;
    for _ in 0..SIDE_EDGE_CHAIN_STEPS {
        if edge::is_closed(target, side)? {
            return Ok(true);
        }
        let Some(far) = edge::other_vertex(target, side, Some(at))? else {
            return Ok(true);
        };
        let here = (vertex::point(target, far)? - from).dot(d);
        if here >= reach {
            return Ok(false);
        }
        if smooth && here < depth - tol {
            return Ok(true);
        }
        let mut next = None;
        for e in vertex::edges(target, far, None)? {
            if e == side || !edge::faces(target, e, None)?.contains(&face_a) {
                continue;
            }
            if next.is_some() {
                return Ok(true);
            }
            next = Some(e);
        }
        let Some(next) = next else {
            return Ok(true);
        };
        if next == fil_edge {
            return Ok(false);
        }
        let (Some(into), Some(out)) = (
            leaving_vertex(k, target, side, far)?,
            leaving_vertex(k, target, next, far)?,
        ) else {
            return Ok(true);
        };
        // the direction into A square to an edge that runs along the blended one: `d`, less what of
        // it runs along the edge (A is flat enough here: the blend reaches no farther)
        let Ok(in_a) = (d + into * -d.dot(into)).unitize() else {
            return Ok(true);
        };
        let beside = d.dot(into).abs() < 0.5;
        let comes_out = beside && out.dot(in_a) < -EFF_ZERO.sqrt();
        if comes_out || concave_beside_material(k, target, next)? == Some(true) {
            return Ok(true);
        }
        smooth = beside && out.dot(in_a) < SMOOTH_TURN;
        (side, at, depth) = (next, far, here);
    }
    Ok(true)
}

/// The sine of the turn under which an outline goes on smoothly ([`outline_comes_back`]).
const SMOOTH_TURN: f64 = 0.05;

/// How deep the bend at V takes the continuing edge E' under the blended edge E continued,
/// on the far side of it from the blend ([`run_on_leaves_the_part`]): E' stands
/// `first x + second x^2` over E continued at the distance `x` past V, to second order
/// (`first` the bend's slope, `second` the difference of the two edges' second orders), over
/// `0 < x <= span`.
///
/// 0 where E' leaves V on the blend's side or along E continued (`first >= 0`). Else, where
/// the curvatures bring E' back (`second > 0`), its depth where it turns back, at
/// `x = -first / (2 second)`: `first^2 / (4 second)`, or its depth at `span` where it turns
/// back past it. Where they never do (`second <= 0`), the bend's own share at `span`,
/// `-first span`: the second order's share there is the turn's to judge, as without a bend.
fn depth_under_edge_continued(first: f64, second: f64, span: f64) -> f64 {
    if first >= 0.0 {
        return 0.0;
    }
    if second > 0.0 {
        let x = (-first / (2.0 * second)).min(span);
        -first * x - second * x * x
    } else {
        -first * span
    }
}

/// The fork's `SmBlendCorner::BallTouchingAt` (54a4ee7; 41a39ec's
/// `RadiusReachingSideEdgeEnd` body): the ball touching the fillet's side face F at its
/// point `p` (F the solver's face that the side edge of `side_eu` bounds) and the fillet's
/// other face G (`other_face`): its radius rho, the root of `dist(p + rho n_F, G) - rho`
/// (its centre `p` offset along F's normal the way the solver offsets F), by bisection on
/// `(0, r]`, r the fillet's radius. Returns `(on_g, within, rho)`: `on_g` where `p` lies on
/// G (rho 0); `within` where the root lies below r (else rho is r).
///
/// Not the fork's (#17780): G is G's surface continued as far as it continues exactly
/// ([`distance_to_surface`]: a plane whole, a cylinder, cone, sphere or torus continued as
/// itself), the surface the solver offsets, not G's surface over its face's own domain. The
/// ball touching F at P, past the corner's vertex, touches G's surface beyond the face's
/// end: dropped on the face's own domain, the centre's foot stopped at the domain's side
/// (the vertex), so the ball came out larger than the round's and a rail that does run past
/// P was found not to.
///
/// # Errors
/// `SM_ERR` when no solver face is F, or a point does not drop on F or G;
/// `SM_ERR_NULL_POINTER` without solver, offset surface or G's surface; those of the drops
/// and the normal.
fn ball_touching_at(
    k: &Kernel,
    target: &Brep,
    solvers: &dyn SweptSolvers,
    fil_eu: EdgeuseId,
    side_eu: EdgeuseId,
    other_face: FaceId,
    p: Point3,
) -> Result<(bool, bool, f64)> {
    let fs = solvers.solver_of_edgeuse(fil_eu)?;
    ball_touching_with(k, target, fs, side_eu, other_face, p, None)
}

/// [`ball_touching_at`] for the solver `fs`: the ball touching F (the solver's face that
/// the side edge of `side_eu` bounds) at its point `p` and the solver's other face G
/// (`other_face`), its radius looked for on `(0, cap]`, `cap` the solver's radius where
/// `None`. Returns `(on_g, within, rho)` as [`ball_touching_at`] does, `rho` being `cap`
/// where the root lies past it.
///
/// # Errors
/// As [`ball_touching_at`].
pub(crate) fn ball_touching_with(
    k: &Kernel,
    target: &Brep,
    fs: &FilletSolver,
    side_eu: EdgeuseId,
    other_face: FaceId,
    p: Point3,
    cap: Option<f64>,
) -> Result<(bool, bool, f64)> {
    let side_faces = [face_of(target, side_eu)?, radial_face(target, side_eu)?];
    let mut f_index = 2;
    for ii in 0..2 {
        let eu = solver_edgeuse(fs, ii)?;
        let face = face_of(target, eu)?;
        if face != other_face && side_faces.contains(&face) {
            f_index = ii;
        }
    }
    if f_index > 1 {
        return Err(unbuildable(OP, CornerStep::SideEdgeOffSolverFaces));
    }
    ball_touching_on(k, target, fs, f_index, other_face, p, cap)
}

/// [`ball_touching_with`] where F is the solver's side `f_index` (0 or 1): the ball touching
/// that side's surface at its point `p` and the solver's other face G (`other_face`).
///
/// # Errors
/// As [`ball_touching_at`], but for the side, which is given.
pub(crate) fn ball_touching_on(
    k: &Kernel,
    target: &Brep,
    fs: &FilletSolver,
    f_index: usize,
    other_face: FaceId,
    p: Point3,
    cap: Option<f64>,
) -> Result<(bool, bool, f64)> {
    let offset_f = &solver_surface(fs, f_index)?.surface;
    let f = offset_f.base_surface();
    let radius = cap.unwrap_or_else(|| offset_f.offset_distance().abs());
    let sign = if offset_f.offset_distance() < 0.0 {
        -1.0
    } else {
        1.0
    };
    let dropped = f.drop_point::<NoObject>(
        k,
        p,
        &f.natural_uv_domain_with_nurb(k)?,
        &DropPointOptions::default(),
    )?;
    if !dropped.success {
        return Err(unbuildable(OP, CornerStep::EndPointOffBaseSurface));
    }
    let normal = f.evaluate_normal(k, dropped.result_uv, Side::Left, Side::Left)?;
    let distance = |rho: f64| -> Result<f64> {
        let centre = p + normal * (sign * rho);
        let gap = distance_to_surface(k, target, other_face, centre)?;
        if gap >= BIG_DOUBLE {
            return Err(unbuildable(OP, CornerStep::EndCentreOffOtherFace));
        }
        Ok(gap - rho)
    };
    // Not upstream (T-7073): a chamfer held at every station is judged by the setback its ball
    // holds where it touches F at `p` and G, against the setback asked (or the cap, scaled from
    // the solver's offsets to the setback), not by its radius against the offset its solver
    // was last set to; the size returned is that setback
    if let Some([d, d2]) = fs.station_setbacks() {
        if d == d2 && offset_f.offset_distance() != 0.0 {
            let limit = cap.map_or(d, |c| d * c / offset_f.offset_distance().abs());
            let on_g_tol =
                zone_tol3d(k, target.face(other_face)?.tolerance).max(target.tolerance());
            let on_g = distance(0.0)? <= on_g_tol;
            if on_g {
                return Ok((true, false, 0.0));
            }
            // the ball touching G: grown until it meets it, up to twenty setbacks
            let reach = 20.0 * d;
            if distance(reach)? > 0.0 {
                return Ok((false, false, f64::INFINITY));
            }
            let (mut lo, mut hi) = (0.0, reach);
            let mut it = 0;
            while it < 100 && hi - lo > EFF_ZERO * (1.0 + reach) {
                let mid = 0.5 * (lo + hi);
                if distance(mid)? > 0.0 {
                    lo = mid;
                } else {
                    hi = mid;
                }
                it += 1;
            }
            let rho = 0.5 * (lo + hi);
            // its foot on G: from its centre down G's distance gradient
            let centre = p + normal * (sign * rho);
            let h = 1e-6 * (1.0 + rho);
            let mut grad = Vec3::ZERO;
            for (axis, e) in [Vec3::X, Vec3::Y, Vec3::Z].into_iter().enumerate() {
                let plus = distance_to_surface(k, target, other_face, centre + e * h)?;
                let minus = distance_to_surface(k, target, other_face, centre - e * h)?;
                let slope = (plus - minus) / (2.0 * h);
                match axis {
                    0 => grad.x = slope,
                    1 => grad.y = slope,
                    _ => grad.z = slope,
                }
            }
            let Ok(grad) = grad.unitize() else {
                return Ok((false, false, f64::INFINITY));
            };
            let foot = centre - grad * rho;
            let c = p.distance(foot) / (2.0 * rho);
            let s2 = 1.0 - c * c;
            if !(rho > 0.0 && c > 0.0 && s2 > 0.0) {
                return Ok((false, false, f64::INFINITY));
            }
            let held = rho * c / s2.sqrt();
            return Ok((false, held < limit, held));
        }
    }
    let mut lo = 0.0;
    let mut hi = radius;
    let at_lo = distance(lo)?;
    let at_hi = distance(hi)?;
    let on_g_tol = zone_tol3d(k, target.face(other_face)?.tolerance).max(target.tolerance());
    let on_g = at_lo <= on_g_tol;
    let within = at_hi < 0.0;
    let mut rho = if on_g { 0.0 } else { radius };
    if on_g || !within {
        return Ok((on_g, within, rho));
    }
    let mut it = 0;
    while it < 100 && hi - lo > EFF_ZERO * (1.0 + radius) {
        let mid = 0.5 * (lo + hi);
        if distance(mid)? > 0.0 {
            lo = mid;
        } else {
            hi = mid;
        }
        it += 1;
    }
    rho = 0.5 * (lo + hi);
    Ok((on_g, within, rho))
}

/// Samples along a side edge whose far end lies back on G (`other_face`) when
/// [`max_ball_over_side_edge`] searches for the largest ball touching F on that edge and G.
const SIDE_EDGE_BALL_SAMPLES: u32 = 48;

/// Not the fork's (#21938): when both ends of a side edge lie on G (`other_face`), the ball
/// radius `rho(t)` touching F along the side edge and G is 0 at both ends and rises to an
/// interior maximum. Where every point along the side edge has a ball smaller than the
/// round's radius (`within` or `on_g`), the round's rail misses the side edge completely,
/// and the largest ball along the edge (less the open margin) is the largest radius whose
/// rail still reaches it. Returns `Ok(None)` if any probe reaches the round's radius (the
/// rail does not pass over the edge) or if no positive ball is found along the edge; when
/// the margin exhausts the peak (`most <= margin`), returns `Ok(Some(0.0))` so the
/// rail-miss verdict is preserved as `NoRoom` with no fitting radius.
///
/// # Errors
/// `SM_ERR_NULL_POINTER` without solver, side edge or curve; those of the evaluations and
/// [`ball_touching_with`].
fn max_ball_over_side_edge(
    k: &Kernel,
    target: &Brep,
    solvers: &dyn SweptSolvers,
    fil_eu: EdgeuseId,
    side_eu: EdgeuseId,
    other_face: FaceId,
) -> Result<Option<f64>> {
    let fs = solvers.solver_of_edgeuse(fil_eu)?;
    let side_edge = edge_of(target, side_eu)?;
    let curve = curve_of(target, side_edge)?;
    let ivl = edge::interval(target, side_edge)?;
    let probe = |t: f64| -> Result<Option<f64>> {
        let p = curve.evaluate_point(k, t)?;
        let (on_g, within, rho) = ball_touching_with(k, target, fs, side_eu, other_face, p, None)?;
        Ok(if on_g {
            Some(0.0)
        } else if within {
            Some(rho)
        } else {
            None
        })
    };
    let mut best_i = 0_u32;
    let mut best_rho = 0.0_f64;
    for i in 1..SIDE_EDGE_BALL_SAMPLES {
        let t = ivl.evaluate(f64::from(i) / f64::from(SIDE_EDGE_BALL_SAMPLES));
        let Some(rho) = probe(t)? else {
            return Ok(None);
        };
        if rho > best_rho {
            best_rho = rho;
            best_i = i;
        }
    }
    if best_i == 0 || best_rho <= 0.0 {
        return Ok(None);
    }
    let gold = 0.5 * (5.0_f64.sqrt() - 1.0);
    let mut a =
        ivl.evaluate(f64::from(best_i.saturating_sub(1)) / f64::from(SIDE_EDGE_BALL_SAMPLES));
    let mut b = ivl.evaluate(f64::from(best_i + 1) / f64::from(SIDE_EDGE_BALL_SAMPLES));
    let mut c = b - gold * (b - a);
    let mut d = a + gold * (b - a);
    let (Some(mut at_c), Some(mut at_d)) = (probe(c)?, probe(d)?) else {
        return Ok(None);
    };
    let mut most = best_rho.max(at_c).max(at_d);
    let mut it = 0;
    while it < 200 && b - a > EFF_ZERO * (1.0 + ivl.length()) {
        if at_c >= at_d {
            b = d;
            d = c;
            at_d = at_c;
            c = b - gold * (b - a);
            let Some(rho) = probe(c)? else {
                return Ok(None);
            };
            at_c = rho;
        } else {
            a = c;
            c = d;
            at_c = at_d;
            d = a + gold * (b - a);
            let Some(rho) = probe(d)? else {
                return Ok(None);
            };
            at_d = rho;
        }
        most = most.max(at_c).max(at_d);
        it += 1;
    }
    let Some(mid_rho) = probe(0.5 * (a + b))? else {
        return Ok(None);
    };
    most = most.max(mid_rho);
    // FitMargin: a thousand of the blended edge's tolerances, matching open end-face fits
    let margin = match eu1::edge(target, fil_eu)? {
        Some(e) => 1000.0 * edge::tolerance(target, e)?,
        None => target.tolerance(),
    };
    let fit = (most - margin).max(0.0);
    Ok(Some(fit))
}

/// The fork's `SmBlendCorner::RadiusReachingSideEdgeEnd` (41a39ec, 54a4ee7): whether the
/// rail at the fillet's radius runs past the far end P of the side edge of `side_eu` (away
/// from the corner's vertex), and the radius at which the rail reaches P (0 when not).
///
/// Not the fork's (#21938): where P itself lies on the fillet's other face G (topologically
/// or within G's zone tolerance), the side edge starts and ends on G; the rail misses it
/// when the largest ball touching F along the side edge and G ([`max_ball_over_side_edge`])
/// stays below the round's radius, instead of treating P's floating-point distance to G as
/// a near-zero root.
///
/// # Errors
/// `SM_ERR_NULL_POINTER` without side edge or far vertex; those of `ball_touching_at`.
#[allow(clippy::too_many_arguments)]
fn radius_reaching_side_edge_end(
    k: &Kernel,
    target: &Brep,
    corner: &FilletCorner,
    solvers: &dyn SweptSolvers,
    fil_eu: EdgeuseId,
    side_eu: EdgeuseId,
    other_face: FaceId,
) -> Result<(bool, f64)> {
    let side_edge = edge_of(target, side_eu)?;
    let far = if edge::start_vertex(target, side_edge)? == corner.vertex {
        edge::end_vertex(target, side_edge)?
    } else {
        edge::start_vertex(target, side_edge)?
    }
    .ok_or_else(|| edge_without_vertex(side_edge))?;
    // A closed side edge has no separate far end.
    if Some(far) == corner.vertex {
        return Ok((false, 0.0));
    }
    let far_on_g = vertex::faces(target, far)?.contains(&other_face);
    let (on, within, fit) = if far_on_g {
        (true, false, 0.0)
    } else {
        ball_touching_at(
            k,
            target,
            solvers,
            fil_eu,
            side_eu,
            other_face,
            vertex::point(target, far)?,
        )?
    };
    if on {
        return match max_ball_over_side_edge(k, target, solvers, fil_eu, side_eu, other_face)? {
            Some(fit) => Ok((true, fit)),
            None => Ok((false, 0.0)),
        };
    }
    let past = within;
    Ok((past, if past { fit } else { 0.0 }))
}

/// Not the fork's (#2364 review, SolidCraft #11360's `a_round_ending_in_an_earlier_round`,
/// WR-697): whether the End's face G (the side edge's face that
/// is not the rail's face F) runs on tangentially past the side edge's far end P, so the rail
/// running past P stays on F and ends on G's tangent continuation. That holds where P has
/// exactly three edges: the side edge (F and G), an edge E2 that bounds F and a face H, and
/// an edge E3 between G and H whose faces meet tangentially at P. There the End takes no
/// single end face. The round meets G and H, which are one smooth surface, and the global
/// merge cuts it there exactly. Rounding an edge into an earlier round does this where the
/// earlier round runs tangentially onto the top face: before the blend corner's End the
/// global merge built it (WR-303) to the volume of rounding both edges together.
///
/// # Errors
/// `SM_ERR_NULL_POINTER` without side edge, far vertex or edge use; those of the topology
/// walks and the tangency test.
fn end_face_runs_on_past_side_edge(
    k: &Kernel,
    target: &mut Brep,
    corner: &FilletCorner,
    side_eu: EdgeuseId,
    rail_face: FaceId,
) -> Result<bool> {
    let side_edge = edge_of(target, side_eu)?;
    let side_faces = [face_of(target, side_eu)?, radial_face(target, side_eu)?];
    if !side_faces.contains(&rail_face) {
        return Ok(false);
    }
    let end_face = if side_faces[0] == rail_face {
        side_faces[1]
    } else {
        side_faces[0]
    };
    if end_face == rail_face {
        return Ok(false);
    }
    let far = if edge::start_vertex(target, side_edge)? == corner.vertex {
        edge::end_vertex(target, side_edge)?
    } else {
        edge::start_vertex(target, side_edge)?
    }
    .ok_or_else(|| edge_without_vertex(side_edge))?;
    let edges = vertex::edges(target, far, None)?;
    if edges.len() != 3 || !edges.contains(&side_edge) {
        return Ok(false);
    }
    let mut on_rail_face = None;
    let mut on_end_face = None;
    for &e in &edges {
        if e == side_edge {
            continue;
        }
        let faces = edge::faces(target, e, None)?;
        if faces.len() != 2 {
            return Ok(false);
        }
        let other = |f: FaceId| faces.iter().copied().find(|&x| x != f);
        if faces.contains(&rail_face) && !faces.contains(&end_face) {
            on_rail_face = other(rail_face).map(|h| (e, h));
        } else if faces.contains(&end_face) && !faces.contains(&rail_face) {
            on_end_face = other(end_face).map(|h| (e, h));
        }
    }
    let (Some((_, h)), Some((e3, h3))) = (on_rail_face, on_end_face) else {
        return Ok(false);
    };
    if h != h3 || h == end_face || h == rail_face {
        return Ok(false);
    }
    let eu = eu1::primary_edgeuse(target, e3)?
        .ok_or_else(|| SolidError::topology(OP, TopologyFailure::EdgeWithoutEdgeuses))?;
    check_tangential_edgeuse_at_vertex(k, target, eu, far, rad_to_deg(corner.tangency_tol_radians))
}

/// Not the fork's (#3465): whether the End `corner` on its end face has a side edge, between a
/// face the blend runs along and the end face, past whose far end the end face runs on
/// tangentially into a face that also bounds that face ([`end_face_runs_on_past_side_edge`]):
/// a rail run past that end then ends on the face beyond the end face, and the End's rib on the
/// end face alone does not close the blend. `false` for any other corner.
///
/// # Errors
/// Those of the topology walks and the tangency test.
pub fn end_face_runs_on_past_a_side_edge(
    k: &Kernel,
    target: &mut Brep,
    corner: &FilletCorner,
) -> Result<bool> {
    if !corner
        .blend
        .is_some_and(super::BlendCorner::is_end_on_end_face)
    {
        return Ok(false);
    }
    let (Some(vertex), Some(&fil_eu)) = (
        corner.filleted_vertex(),
        corner.solver_eus.as_deref().and_then(<[_]>::first),
    ) else {
        return Ok(false);
    };
    let fil_edge = edge_of(target, fil_eu)?;
    let fil_faces = [face_of(target, fil_eu)?, radial_face(target, fil_eu)?];
    for e in vertex::edges(target, vertex, None)? {
        if e == fil_edge {
            continue;
        }
        let Some(side_eu) = eu1::primary_edgeuse(target, e)? else {
            continue;
        };
        let side_faces = [face_of(target, side_eu)?, radial_face(target, side_eu)?];
        for &rail in &fil_faces {
            if side_faces.contains(&rail)
                && end_face_runs_on_past_side_edge(k, target, corner, side_eu, rail)?
            {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Not the fork's (#15767): whether the rail's face F (`rail_face`) runs on tangentially past
/// the side edge's far end P onto a face X, so that a rail past P rolls over that tangent
/// edge onto X (the solver's `ProcessRollOver`, after the corners' edges) and ends on the
/// edge between X and the end face ([`side_edgeuse_across_rolled_edge`]), not past the side
/// edge. The rail continued on F's surface past P is what the corner sees before the roll-over.
/// `false` where the walk fails: the End is then refused as on main ([`proven_or_main`]).
///
/// # Errors
/// Those `SolidError::is_unported_or_cancelled` passes on (cancellation, unported callees,
/// unavailable face trims, a spent certificate budget) only.
fn rail_rolls_on_past_side_edge(
    k: &Kernel,
    target: &mut Brep,
    corner: &FilletCorner,
    side_eu: EdgeuseId,
    rail_face: FaceId,
) -> Result<bool> {
    proven_or_main(rail_rolls_on_past_side_edge_walk(
        k, target, corner, side_eu, rail_face,
    ))
}

/// Not the fork's (#15767): an unproven roll-over test as main's path. Each of
/// [`rail_rolls_on_past_side_edge`] and [`end_section_rolls_over`] gates a branch main did
/// not have, taken in place of main's refusal of an End whose rail runs past its side edge;
/// a failure inside the test proves no roll-over, so it is `false` and the End is refused as
/// on main, not ended in a bare error main never reached. Errors that
/// `SolidError::is_unported_or_cancelled` passes on still propagate.
///
/// # Errors
/// `r`'s error where `SolidError::is_unported_or_cancelled` passes it on.
fn proven_or_main(r: Result<bool>) -> Result<bool> {
    match r {
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Err(_) => Ok(false),
        ok => ok,
    }
}

/// The walk of [`rail_rolls_on_past_side_edge`].
///
/// # Errors
/// `SM_ERR_NULL_POINTER` without side edge or far vertex; those of the continuation.
fn rail_rolls_on_past_side_edge_walk(
    k: &Kernel,
    target: &mut Brep,
    corner: &FilletCorner,
    side_eu: EdgeuseId,
    rail_face: FaceId,
) -> Result<bool> {
    let side_edge = edge_of(target, side_eu)?;
    let far = if edge::start_vertex(target, side_edge)? == corner.vertex {
        edge::end_vertex(target, side_edge)?
    } else {
        edge::start_vertex(target, side_edge)?
    }
    .ok_or_else(|| edge_without_vertex(side_edge))?;
    let Some(beyond) = side_edgeuse_across_rolled_edge(
        k,
        target,
        side_eu,
        far,
        None,
        corner.tangency_tol_radians,
    )?
    else {
        return Ok(false);
    };
    // the continuation lies on the end face: the face rolled over is F's neighbour
    Ok(eu1::face(target, beyond)? != Some(rail_face))
}

/// Not the fork's (#15767): whether the cross-section of the round at its other rail's end
/// (`g_end`, the rail end on the fillet's other face G at the end face) has already rolled
/// over the tangent edge the rail on F (`rail_face`) runs on past: the ball of the round's
/// radius touching G at that point (its centre offset along G's normal as the solver offsets
/// G) touches F's surface off the face F. Only then does the whole roll-over lie before the
/// end face, so the rolled rail ends on the edge beyond (`rail_rolls_on_past_side_edge`) and
/// the fillet's pieces each keep four sides. Where that ball still touches F inside the
/// face, the section through the roll-over point square to the edge meets G past the end
/// face, the seam between the round's pieces crosses the end face and the piece rolled over
/// is three-sided, which the corner's pieces do not represent: the End is then refused as
/// one whose rail runs past its side edge.
///
/// `true` only where the roll-over is proven: G's rail end is solved, the solver's two
/// surfaces are G's and F's, both drops succeed and the foot lies off F. Anything that
/// proves nothing (an unsolved rail end, a solver whose faces are not G and F, a drop that
/// fails, or a failure of the test itself, [`proven_or_main`]) is `false`, and the End is
/// refused as on main, naming the radius at which the rail reaches the side edge's end.
///
/// `g_end` is `None` where G's rail end missed its own side edge too (a second miss on a
/// non-cliff End: its rail end was found on the side edge's line continued past the edge's
/// end, or not at all). That rail end is not a point of the round at the end face, so the
/// section through it proves nothing, and nothing proves the second miss rolls over either:
/// `false`, before any lookup, and the End is refused as before #20757.
///
/// # Errors
/// Those `SolidError::is_unported_or_cancelled` passes on (cancellation, unported callees,
/// unavailable face trims, a spent certificate budget) only.
#[allow(clippy::too_many_arguments)]
fn end_section_rolls_over(
    k: &Kernel,
    target: &mut Brep,
    pseudo: &FilletBrep,
    solvers: &dyn SweptSolvers,
    fil_eu: EdgeuseId,
    other_face: FaceId,
    rail_face: FaceId,
    g_end: Option<VertexId>,
) -> Result<bool> {
    let Some(g_end) = g_end else {
        return Ok(false);
    };
    proven_or_main(end_section_rolled_over_at(
        k, target, pseudo, solvers, fil_eu, other_face, rail_face, g_end,
    ))
}

/// The test of [`end_section_rolls_over`], `false` where it proves nothing.
///
/// # Errors
/// `SM_ERR_NULL_POINTER` without solver surface; those of the drops and the classification.
#[allow(clippy::too_many_arguments)]
fn end_section_rolled_over_at(
    k: &Kernel,
    target: &mut Brep,
    pseudo: &FilletBrep,
    solvers: &dyn SweptSolvers,
    fil_eu: EdgeuseId,
    other_face: FaceId,
    rail_face: FaceId,
    g_end: VertexId,
) -> Result<bool> {
    if !pseudo.fillet_vertex(g_end)?.is_processed() {
        return Ok(false);
    }
    let fs = solvers.solver_of_edgeuse(fil_eu)?;
    let mut g_index = 2;
    let mut f_index = 2;
    for ii in 0..2 {
        let face = face_of(target, solver_edgeuse(fs, ii)?)?;
        if face == other_face {
            g_index = ii;
        } else if face == rail_face {
            f_index = ii;
        }
    }
    if g_index > 1 || f_index > 1 {
        return Ok(false);
    }
    let offset_g = &solver_surface(fs, g_index)?.surface;
    let g = offset_g.base_surface();
    let sign = if offset_g.offset_distance() < 0.0 {
        -1.0
    } else {
        1.0
    };
    let p = pseudo.vertex_point(g_end)?;
    let on_g = g.drop_point::<NoObject>(
        k,
        p,
        &g.natural_uv_domain_with_nurb(k)?,
        &DropPointOptions::default(),
    )?;
    if !on_g.success {
        return Ok(false);
    }
    let normal = g.evaluate_normal(k, on_g.result_uv, Side::Left, Side::Left)?;
    let centre = p + normal * (sign * offset_g.offset_distance().abs());
    let f = solver_surface(fs, f_index)?.surface.base_surface();
    let on_f = f.drop_point::<NoObject>(
        k,
        centre,
        &f.natural_uv_domain_with_nurb(k)?,
        &DropPointOptions::default(),
    )?;
    if !on_f.success {
        return Ok(false);
    }
    let foot = f.evaluate_point(k, on_f.result_uv)?;
    let zone = zone_tol3d(k, target.face(rail_face)?.tolerance);
    let mut class = PointClassification::new(zone);
    point_3d_classify(
        k,
        target,
        rail_face,
        foot,
        zone,
        true,
        &mut class,
        Point3dClassifyOptions::default(),
    )?;
    Ok(class.point_class() != PointClassType::Face)
}

/// Not the fork's (SolidCraft's `smooth_edges_and_unfinished_tangent_chains_are_refused_saying_why`,
/// after #2656): whether this End is one where the blended edge runs on tangentially at the
/// vertex into an edge not blended, and the blend run on runs out of the part
/// ([`continuing_edges`] with and without that test). Such a round has no end rib to stop at:
/// a rail past its side edge's far end goes on until the round leaves the material, and the
/// global merge cuts it there, as it does where the rail stays on the side edge.
///
/// # Errors
/// `SM_ERR_NULL_POINTER` without the corner's blended edge use, edge uses or vertex; those of
/// [`continuing_edges`].
fn blend_runs_out_past_vertex(
    k: &Kernel,
    target: &mut Brep,
    corner: &FilletCorner,
) -> Result<bool> {
    let fil_eu = corner
        .solver_eus
        .as_deref()
        .and_then(<[EdgeuseId]>::first)
        .copied()
        .ok_or_else(|| filleted_eus_not_given(corner))?;
    let all = corner
        .all_eus
        .as_ref()
        .ok_or_else(|| bad_input(OP, CornerInput::RingNotSet, None))?;
    let vertex = corner_vertex(corner)?;
    let tol = rad_to_deg(corner.tangency_tol_radians);
    let continues = continuing_edges(k, target, vertex, fil_eu, all, tol, &[], true, false)?;
    if continues.is_empty() {
        return Ok(false);
    }
    if corner.runs_up {
        return Ok(true);
    }
    let capped = continuing_edges(k, target, vertex, fil_eu, all, tol, &[], true, true)?;
    Ok(capped.is_empty())
}

/// Not the fork's (#21936): where the End's blend runs on past the vertex (its rail past the
/// far end of its side edge, [`blend_runs_out_past_vertex`]) into the part rather than out of
/// it, the fork's refusal of a rail past its side edge's end
/// (`SmBlendCorner::RefuseEndPastSideEdge`). The side edge is followed along the rail's face F
/// across the vertices where F's next edge goes on from it smoothly (within the corner's
/// tangency tolerance), to its end P. Where F's edge leaving P is concave (F meets a face
/// standing over it there, as a slot's wall meets the slot's end wall), the rail past P runs
/// into the material behind that face: the blend run on cannot leave the part there, and
/// nothing else ends it. The fit is the ball touching F at P and the fillet's other face G
/// ([`ball_touching_at`]), the largest whose rail still reaches P (a chamfer's by the ball
/// whose chord it is). `None` where F's edge at P is not concave, the walk finds no single
/// next edge of F, P lies on G, or the blend's own ball does not reach P.
///
/// # Errors
/// Those of the topology walks, the convexity test and [`ball_touching_at`].
#[allow(clippy::too_many_arguments)]
fn run_on_into_the_part(
    k: &Kernel,
    target: &mut Brep,
    corner: &FilletCorner,
    solvers: &dyn SweptSolvers,
    fil_eu: EdgeuseId,
    side_eu: EdgeuseId,
    other_face: FaceId,
    rail_face: FaceId,
) -> Result<Option<EndRefusal>> {
    let Some(far) = side_edges_end_into_the_part(k, target, corner, side_eu, rail_face)? else {
        return Ok(None);
    };
    let (on_g, within, fit) = ball_touching_at(
        k,
        target,
        solvers,
        fil_eu,
        side_eu,
        other_face,
        vertex::point(target, far)?,
    )?;
    if on_g || !within {
        return Ok(None);
    }
    Ok(Some(EndRefusal {
        comment: describe_end_past_side_edge(fit),
        fit,
        edge: eu1::edge(target, fil_eu)?,
        reason: None,
        narrow_end_face: None,
    }))
}

/// Not the fork's (#21936): the End's side edge of `side_eu` followed along the rail's face F
/// (`rail_face`) from the corner's vertex, across the vertices where F's next edge goes on
/// from it smoothly (within the corner's tangency tolerance), to its end P, where F's next
/// edge is concave: P, past which a rail on F runs into the material behind the face F meets
/// there ([`run_on_into_the_part`]). `None` where that edge is not concave, the walk finds no
/// single next edge of F, or a side edge is closed.
///
/// # Errors
/// Those of the topology walks and the convexity test.
fn side_edges_end_into_the_part(
    k: &Kernel,
    target: &mut Brep,
    corner: &FilletCorner,
    side_eu: EdgeuseId,
    rail_face: FaceId,
) -> Result<Option<VertexId>> {
    let Some(mut at) = corner.vertex else {
        return Ok(None);
    };
    let smooth = det::cos(corner.tangency_tol_radians);
    let mut side = edge_of(target, side_eu)?;
    for _ in 0..SIDE_EDGE_CHAIN_STEPS {
        if edge::is_closed(target, side)? {
            return Ok(None);
        }
        let Some(far) = edge::other_vertex(target, side, Some(at))? else {
            return Ok(None);
        };
        let mut next = None;
        for e in vertex::edges(target, far, None)? {
            if e == side || !edge::faces(target, e, None)?.contains(&rail_face) {
                continue;
            }
            if next.is_some() {
                return Ok(None);
            }
            next = Some(e);
        }
        let Some(next) = next else {
            return Ok(None);
        };
        let (Some(into), Some(out)) = (
            leaving_vertex(k, target, side, far)?,
            leaving_vertex(k, target, next, far)?,
        ) else {
            return Ok(None);
        };
        // the next edge of F goes on from the side edge smoothly: the side edge continued
        if -into.dot(out) >= smooth {
            (side, at) = (next, far);
            continue;
        }
        return Ok(is_concave_edge(k, target, next)?.then_some(far));
    }
    Ok(None)
}

/// Not the fork's (#21936): at an End on its end face whose blend runs on past the vertex
/// ([`blend_runs_out_past_vertex`]), the radius of the ball touching the rail's face F at the
/// end P of its side edges, where a rail on F past P would run into the part
/// ([`side_edges_end_into_the_part`]), and the fillet's other face G: the size at which the
/// rail reaches P, the bound [`run_on_into_the_part`] refuses past (a chamfer's by the ball
/// whose chord it is). F is the face the blended edge shares with the edge it runs on into
/// ([`continuing_edges`], without the run-out test). Looked for up to `cap`. With the blended
/// edge; `None` where any of that does not apply or the ball is larger than `cap`.
///
/// # Errors
/// Those of the topology walks, [`continuing_edges`] and the ball.
pub fn fit_of_end_into_the_part(
    k: &Kernel,
    target: &mut Brep,
    corner: &FilletCorner,
    solvers: &dyn SweptSolvers,
    cap: f64,
) -> Result<Option<(f64, EdgeId)>> {
    let on_end_face = corner
        .blend
        .is_some_and(super::BlendCorner::is_end_on_end_face);
    let (true, Some(&[fil_eu]), Some(all)) = (
        on_end_face,
        corner.solver_eus.as_deref(),
        corner.all_eus.as_deref(),
    ) else {
        return Ok(None);
    };
    if !blend_runs_out_past_vertex(k, target, corner)? {
        return Ok(None);
    }
    let vertex = corner_vertex(corner)?;
    let tol = rad_to_deg(corner.tangency_tol_radians);
    let continues = continuing_edges(k, target, vertex, fil_eu, all, tol, &[], true, false)?;
    let Some(&next) = continues.first() else {
        return Ok(None);
    };
    let fil_faces = [face_of(target, fil_eu)?, radial_face(target, fil_eu)?];
    let mut side = None;
    for eu in edge::edgeuses(target, next, None, None)? {
        if fil_faces.contains(&face_of(target, eu)?) {
            side = Some(eu);
        }
    }
    let Some(side_eu) = side else {
        return Ok(None);
    };
    let rail = face_of(target, side_eu)?;
    let other_face = if fil_faces[0] == rail {
        fil_faces[1]
    } else {
        fil_faces[0]
    };
    let Some(far) = side_edges_end_into_the_part(k, target, corner, side_eu, rail)? else {
        return Ok(None);
    };
    let fs = solvers.solver_of_edgeuse(fil_eu)?;
    let (on_g, within, fit) = ball_touching_with(
        k,
        target,
        fs,
        side_eu,
        other_face,
        vertex::point(target, far)?,
        Some(cap),
    )?;
    if on_g || !within {
        return Ok(None);
    }
    Ok(Some((fit, edge_of(target, fil_eu)?)))
}

/// The unit tangent of `e` at its end `v`, pointing away from `v`; `None` where it cannot be
/// evaluated or vanishes.
///
/// # Errors
/// Those of the vertex lookup.
fn leaving_vertex(k: &Kernel, target: &Brep, e: EdgeId, v: VertexId) -> Result<Option<Vec3>> {
    let at_start = edge::start_vertex(target, e)? == Some(v);
    let Ok(tangent) = edge::end_tangent(k, target, e, at_start) else {
        return Ok(None);
    };
    let Ok(tangent) = tangent.unitize() else {
        return Ok(None);
    };
    Ok(Some(if at_start { tangent } else { -tangent }))
}

/// The fork's `SmBlendCorner::DescribeEndPastSideEdge` (41a39ec): the reason of a refusal
/// of an End whose rail runs past its side edge's far end, naming `fit`.
#[must_use]
pub fn describe_end_past_side_edge(fit: f64) -> String {
    format!(
        "Fillet Error: the round's contact line runs past the end of its side edge at the corner (onto the faces beyond): a radius below {} fits",
        c_general(fit, 0, 6)
    )
}

/// The most steps [`side_edge_chain_to`] walks and the most edges a rail's end is looked
/// for along (the fork's `SideEdgeChainTo` and `CalcEdgeOnEdge` bound, 64).
pub const SIDE_EDGE_CHAIN_STEPS: usize = 64;

/// The fork's `sm_SideEdgeuseAcrossSeamVertex` (`SmBlendCorner.cpp`, 63c7962): the side
/// edge of `eu` (on the rail's face F, its radial on the end face G) continued across its
/// end `at`, where it is split only by a seam: when `at`'s only other edges are N, which
/// continues the side edge G1 at `at` (within `ang_tol_deg`) between the same two faces,
/// and a seam of F or G (both its sides on that one face), N's edge use on `eu`'s faceuse.
/// `None` otherwise, and for a closed side edge or an `at` that is not its end.
///
/// # Errors
/// Those of the topology walks, the seam test and the tangent test.
pub fn side_edgeuse_across_seam_vertex(
    k: &Kernel,
    target: &mut Brep,
    eu: EdgeuseId,
    at: VertexId,
    ang_tol_deg: f64,
) -> Result<Option<EdgeuseId>> {
    side_edgeuse_across_vertex(k, target, eu, at, ang_tol_deg, false)
}

/// [`side_edgeuse_across_seam_vertex`], also stepping across a degree-2 leftover split vertex
/// (`edges.len() == 2`, tangency-labs/solidcraft#41072): when `at`'s only other edge is `N`,
/// continuing the side edge G1 at `at` between the same two faces, returns `N`'s edge use on
/// `eu`'s faceuse. For unblended side-edge walks only (a picked edge's seam rules stay in
/// [`side_edgeuse_across_seam_vertex`]).
///
/// # Errors
/// Those of the topology walks, the seam test and the tangent test.
pub fn side_edgeuse_across_seam_or_split_vertex(
    k: &Kernel,
    target: &mut Brep,
    eu: EdgeuseId,
    at: VertexId,
    ang_tol_deg: f64,
) -> Result<Option<EdgeuseId>> {
    side_edgeuse_across_vertex(k, target, eu, at, ang_tol_deg, true)
}

fn side_edgeuse_across_vertex(
    k: &Kernel,
    target: &mut Brep,
    eu: EdgeuseId,
    at: VertexId,
    ang_tol_deg: f64,
    allow_split: bool,
) -> Result<Option<EdgeuseId>> {
    let Some(radial) = eu1::radial(target, eu)? else {
        return Ok(None);
    };
    let Some(e) = eu1::edge(target, eu)? else {
        return Ok(None);
    };
    if edge::is_closed(target, e)?
        || (edge::start_vertex(target, e)? != Some(at) && edge::end_vertex(target, e)? != Some(at))
    {
        return Ok(None);
    }
    let (Some(f), Some(g)) = (eu1::face(target, eu)?, eu1::face(target, radial)?) else {
        return Ok(None);
    };
    if f == g {
        return Ok(None);
    }
    let edges = vertex::edges(target, at, None)?;
    let n = if allow_split && edges.len() == 2 {
        let Some(&other) = edges.iter().find(|&&x| x != e) else {
            return Ok(None);
        };
        other
    } else if edges.len() == 3 {
        let mut next_edge = None;
        let mut seam = None;
        for &x in &edges {
            if x == e {
                continue;
            }
            let faces = edge::faces(target, x, None)?;
            let mut one_face = faces.first().is_some_and(|&f0| f0 == f || f0 == g);
            for &fk in faces.iter().skip(1) {
                one_face = one_face && Some(&fk) == faces.first();
            }
            if one_face && edge::is_seam(k, target, x)? {
                seam = Some(x);
            } else {
                next_edge = Some(x);
            }
        }
        let (Some(n), Some(_)) = (next_edge, seam) else {
            return Ok(None);
        };
        n
    } else {
        return Ok(None);
    };
    if edge::is_closed(target, n)? {
        return Ok(None);
    }
    let Ok(uses) = edge::edgeuses(target, n, None, None) else {
        return Ok(None);
    };
    let faceuse = eu1::faceuse(target, eu)?;
    let mut next = None;
    for &x in &uses {
        if next.is_some() {
            break;
        }
        if eu1::faceuse(target, x)? == faceuse {
            if let Some(r) = eu1::radial(target, x)? {
                if eu1::face(target, r)? == Some(g) {
                    next = Some(x);
                }
            }
        }
    }
    let Some(next) = next else {
        return Ok(None);
    };
    let (g1, _) = crate::blend::fillet_corner::p1::test_g1_continuity(
        k,
        target,
        Some(at),
        Some(e),
        Some(n),
        ang_tol_deg,
    )?;
    Ok(g1.then_some(next))
}

/// Not the fork's (solidcore-native, [`crate::blend::fillet_tangent_rollover`]): the side edge of `eu` continued across
/// its end `at` where a smooth (tangent) edge T leaves it:
/// - At a 3-edge vertex: `eu`'s edge E lies between a face F and the end face P, T between F and
///   a face X it meets tangentially, and the third edge N at `at` between X and P. Returns N's
///   edge use on P (the face E and N share, so its radial is on X).
/// - At a 4-edge grid vertex (when `rolled` is `Some(X0)`): E lies between F0 and F1, smooth
///   tangent edges T0 (F0/X0) and T1 (F1/X1) leave `at`, and the fourth edge N lies between X0
///   and X1 (as where two adjacent chain rounds both roll over narrow strips onto adjacent
///   smooth faces). Returns N's edge use on X1 (so its radial is on X0 = `rolled`).
/// - At a closed wall's seam (when `rolled` is given): E is the seam of F, T F's closed rim and N
///   the seam of X ([`seam_edgeuse_across_rolled_edge`]).
///
/// A rail rolled over T onto X the whole length ends on N, not on F's side edge, as a rail
/// continues across a seam's vertex ([`side_edgeuse_across_seam_vertex`]). Given `rolled`, X must
/// be that face. `None` otherwise, and for a closed edge or an `at` that is not E's end.
///
/// # Errors
/// Those of the topology walks and the tangency test.
pub fn side_edgeuse_across_rolled_edge(
    k: &Kernel,
    target: &mut Brep,
    eu: EdgeuseId,
    at: VertexId,
    rolled: Option<FaceId>,
    tangency_tol_rad: f64,
) -> Result<Option<EdgeuseId>> {
    let Some(e) = eu1::edge(target, eu)? else {
        return Ok(None);
    };
    if edge::is_closed(target, e)?
        || (edge::start_vertex(target, e)? != Some(at) && edge::end_vertex(target, e)? != Some(at))
    {
        return Ok(None);
    }
    let e_faces = edge::faces(target, e, None)?;
    let edges = vertex::edges(target, at, None)?;
    if let (&[wall], Some(rolled_face)) = (e_faces.as_slice(), rolled) {
        return seam_edgeuse_across_rolled_edge(
            k,
            target,
            eu,
            at,
            wall,
            rolled_face,
            tangency_tol_rad,
        );
    }
    if e_faces.len() != 2 {
        return Ok(None);
    }
    let others: Vec<EdgeId> = edges.iter().copied().filter(|&x| x != e).collect();
    if edges.len() == 3 {
        // the vertex's three edges hold E, so two others are left unless the body's vertex
        // does not list E among its edges
        let &[a, b] = others.as_slice() else {
            return Err(bad_input_with(
                OP,
                CornerInput::TopologyMismatch,
                Some(EntityRef::Vertex(at)),
                SM_ERR_NULL_POINTER,
            ));
        };
        for (t, n) in [(a, b), (b, a)] {
            let t_faces = edge::faces(target, t, None)?;
            let n_faces = edge::faces(target, n, None)?;
            // T: F (a face of E) and X; N: X and P (E's other face)
            let Some(&f) = t_faces.iter().find(|f| e_faces.contains(f)) else {
                continue;
            };
            let Some(&x) = t_faces.iter().find(|&&g| g != f) else {
                continue;
            };
            let Some(&p) = e_faces.iter().find(|&&g| g != f) else {
                continue;
            };
            if !n_faces.contains(&x)
                || !n_faces.contains(&p)
                || x == p
                || rolled.is_some_and(|r| r != x)
                || edge::is_closed(target, n)?
            {
                continue;
            }
            let (tangent, _) = crate::blend::fillet_solver::p1::test_manifold_tangent_rollover(
                k,
                target,
                t,
                tangency_tol_rad,
            )?;
            if !tangent {
                continue;
            }
            for y in edge::edgeuses(target, n, None, None)? {
                if eu1::face(target, y)? == Some(p) {
                    return Ok(Some(y));
                }
            }
        }
        return Ok(None);
    }
    let Some(rolled_face) = rolled else {
        return Ok(None);
    };
    if edges.len() != 4 {
        return Ok(None);
    }
    let &[a, b, c] = others.as_slice() else {
        return Err(bad_input_with(
            OP,
            CornerInput::TopologyMismatch,
            Some(EntityRef::Vertex(at)),
            SM_ERR_NULL_POINTER,
        ));
    };
    let &[f_a, f_b] = e_faces.as_slice() else {
        return Ok(None);
    };
    // Four-edge grid vertex: E (F0/F1), smooth T0 (F0/X0) and T1 (F1/X1), continuation N (X0/X1)
    // with X0 == rolled_face. Return N's edgeuse on X1 so its radial lies on rolled_face.
    let triples = [
        (a, b, c),
        (b, a, c),
        (a, c, b),
        (c, a, b),
        (b, c, a),
        (c, b, a),
    ];
    for (t0, t1, n) in triples {
        if edge::is_closed(target, n)? {
            continue;
        }
        let n_faces = edge::faces(target, n, None)?;
        if n_faces.len() != 2 || !n_faces.contains(&rolled_face) {
            continue;
        }
        let Some(&x1) = n_faces.iter().find(|&&g| g != rolled_face) else {
            continue;
        };
        if x1 == f_a || x1 == f_b || rolled_face == f_a || rolled_face == f_b {
            continue;
        }
        let t0_faces = edge::faces(target, t0, None)?;
        let t1_faces = edge::faces(target, t1, None)?;
        let matches_sides = [(f_a, f_b), (f_b, f_a)].iter().any(|&(f0, f1)| {
            t0_faces.len() == 2
                && t1_faces.len() == 2
                && t0_faces.contains(&f0)
                && t0_faces.contains(&rolled_face)
                && t1_faces.contains(&f1)
                && t1_faces.contains(&x1)
        });
        if !matches_sides {
            continue;
        }
        let (tan0, _) = crate::blend::fillet_solver::p1::test_manifold_tangent_rollover(
            k,
            target,
            t0,
            tangency_tol_rad,
        )?;
        if !tan0 {
            continue;
        }
        let (tan1, _) = crate::blend::fillet_solver::p1::test_manifold_tangent_rollover(
            k,
            target,
            t1,
            tangency_tol_rad,
        )?;
        if !tan1 {
            continue;
        }
        for y in edge::edgeuses(target, n, None, None)? {
            if eu1::face(target, y)? == Some(x1) {
                return Ok(Some(y));
            }
        }
    }
    Ok(None)
}

/// Not the fork's (SolidCraft #43033): [`side_edgeuse_across_rolled_edge`] where the side edge
/// of `eu` is the seam of a closed face, `wall` (a boss's wall), which lies on both its sides. At
/// the seam's end `at` the wall's closed rim runs smoothly onto `rolled_face` (the round on the
/// boss's top edge), whose own seam starts there. A round on the closed edge at the wall's other
/// end, rolled over the rim onto `rolled_face`, ends on that next seam: the wall seam's parameters
/// are the wall's, and those past its end name no point of `rolled_face`.
///
/// Both uses of the next seam lie on `rolled_face`, one at each end of its period, so the face
/// does not tell which one continues `eu`: it is the one in `eu`'s shell that leaves `at` where
/// `eu` arrives there, or arrives where `eu` leaves. Returns that use's radial, as the callers
/// take the radial. `None` where the edges at `at` are not those three.
///
/// # Errors
/// Those of the topology walks and the tangency test.
fn seam_edgeuse_across_rolled_edge(
    k: &Kernel,
    target: &mut Brep,
    eu: EdgeuseId,
    at: VertexId,
    wall: FaceId,
    rolled_face: FaceId,
    tangency_tol_rad: f64,
) -> Result<Option<EdgeuseId>> {
    let Some(wall_seam) = eu1::edge(target, eu)? else {
        return Ok(None);
    };
    if wall == rolled_face {
        return Ok(None);
    }
    let mut other_edges = vertex::edges(target, at, None)?;
    other_edges.retain(|&edge| edge != wall_seam);
    let &[first, second] = other_edges.as_slice() else {
        return Ok(None);
    };
    // the rim is the closed one of the two
    let first_is_closed = edge::is_closed(target, first)?;
    let second_is_closed = edge::is_closed(target, second)?;
    if first_is_closed == second_is_closed {
        return Ok(None);
    }
    let rim = if first_is_closed { first } else { second };
    let next_seam = if first_is_closed { second } else { first };

    let rim_faces = edge::faces(target, rim, None)?;
    let rim_joins_them = rim_faces.contains(&wall) && rim_faces.contains(&rolled_face);
    let next_seam_faces = edge::faces(target, next_seam, None)?;
    if !rim_joins_them || next_seam_faces != [rolled_face] {
        return Ok(None);
    }
    let (rim_is_smooth, _) = crate::blend::fillet_solver::p1::test_manifold_tangent_rollover(
        k,
        target,
        rim,
        tangency_tol_rad,
    )?;
    if !rim_is_smooth {
        return Ok(None);
    }

    let shell = eu1::shell(target, eu)?;
    let wall_use_leaves = leaves_vertex(target, eu, wall_seam, at)?;
    for next_use in edge::edgeuses(target, next_seam, None, None)? {
        let same_shell = eu1::shell(target, next_use)? == shell;
        let next_use_leaves = leaves_vertex(target, next_use, next_seam, at)?;
        if same_shell && next_use_leaves != wall_use_leaves {
            return eu1::radial(target, next_use);
        }
    }
    Ok(None)
}

/// Whether the use `eu` of the open edge `edge` starts at `vertex`, one of the edge's ends.
///
/// # Errors
/// Those of the topology queries.
fn leaves_vertex(target: &Brep, eu: EdgeuseId, edge: EdgeId, vertex: VertexId) -> Result<bool> {
    let edge_starts_here = edge::start_vertex(target, edge)? == Some(vertex);
    let runs_with_edge = eu1::orientation(target, eu)? == OrientType::Same;
    Ok(edge_starts_here == runs_with_edge)
}

/// Not the fork's (#23834): the side edge of `eu` continued across its end `at` where the end
/// face runs on tangentially past it ([`end_face_runs_on_past_side_edge`]'s vertex): `eu`'s
/// edge E lies between the rail's face F (`eu`'s face) and the end face G, the edge N at `at`
/// between F and a face H, and the third edge between G and H, whose faces meet tangentially at
/// `at`. G and H are one smooth surface there, so a rail that runs past E's end along F ends on
/// N, as a rail continues across a seam's vertex ([`side_edgeuse_across_seam_vertex`]) or
/// across a rolled-over edge ([`side_edgeuse_across_rolled_edge`]): a rib's top round whose
/// rail passes the ends of the fillets at the rib's foot ends on those fillets' rims on the
/// top. `rail_face` is F, one of E's faces. Returns N's edge use on F. `None` otherwise, and for
/// a closed edge or an `at` that is not E's end.
///
/// # Errors
/// Those of the topology walks and the tangency test.
pub fn side_edgeuse_across_end_face_run_on(
    k: &Kernel,
    target: &mut Brep,
    eu: EdgeuseId,
    at: VertexId,
    rail_face: FaceId,
    ang_tol_deg: f64,
) -> Result<Option<EdgeuseId>> {
    let Some(radial) = eu1::radial(target, eu)? else {
        return Ok(None);
    };
    let Some(e) = eu1::edge(target, eu)? else {
        return Ok(None);
    };
    if edge::is_closed(target, e)?
        || (edge::start_vertex(target, e)? != Some(at) && edge::end_vertex(target, e)? != Some(at))
    {
        return Ok(None);
    }
    let (Some(a), Some(b)) = (eu1::face(target, eu)?, eu1::face(target, radial)?) else {
        return Ok(None);
    };
    // F the rail's face, G the end face: E's two faces
    let (f, g) = if a == rail_face {
        (a, b)
    } else if b == rail_face {
        (b, a)
    } else {
        return Ok(None);
    };
    if f == g {
        return Ok(None);
    }
    let edges = vertex::edges(target, at, None)?;
    if edges.len() != 3 {
        return Ok(None);
    }
    // N between F and H, the third edge between G and the same H
    let (mut on_f, mut on_g) = (None, None);
    for &x in &edges {
        if x == e {
            continue;
        }
        let faces = edge::faces(target, x, None)?;
        let [a, b] = faces.as_slice() else {
            return Ok(None);
        };
        let other = |of: FaceId| {
            if *a == of {
                Some(*b)
            } else if *b == of {
                Some(*a)
            } else {
                None
            }
        };
        if let Some(h) = other(f).filter(|&h| h != g) {
            on_f = Some((x, h));
        } else if let Some(h) = other(g).filter(|&h| h != f) {
            on_g = Some((x, h));
        }
    }
    let (Some((n, h)), Some((t, h_g))) = (on_f, on_g) else {
        return Ok(None);
    };
    if h != h_g || h == f || h == g || edge::is_closed(target, n)? {
        return Ok(None);
    }
    // F meets H at a sharp edge N: where N is tangent too, the rail's face runs on into H
    // and the rail rolls over N ([`side_edgeuse_across_rolled_edge`]), which is not this end
    let n_eu = eu1::primary_edgeuse(target, n)?
        .ok_or_else(|| SolidError::topology(OP, TopologyFailure::EdgeWithoutEdgeuses))?;
    if check_tangential_edgeuse_at_vertex(k, target, n_eu, at, ang_tol_deg)? {
        return Ok(None);
    }
    // G runs on into H tangentially: within the kernel's angle tolerance, not the corner's
    // tangency tolerance (#5181: a 220 mm chamfer's end face meets an 8° taper, inside the
    // corner's 10°, and its rail runs on past the side edge onto the taper's line as before)
    let t_eu = eu1::primary_edgeuse(target, t)?
        .ok_or_else(|| SolidError::topology(OP, TopologyFailure::EdgeWithoutEdgeuses))?;
    let run_on_tol_deg = ang_tol_deg.min(crate::geom::tol::ANG_TOL_DEG);
    if !check_tangential_edgeuse_at_vertex(k, target, t_eu, at, run_on_tol_deg)? {
        return Ok(None);
    }
    for x in edge::edgeuses(target, n, None, None)? {
        if eu1::face(target, x)? != Some(f) {
            continue;
        }
        if let Some(r) = eu1::radial(target, x)? {
            if eu1::face(target, r)? == Some(h) {
                return Ok(Some(x));
            }
        }
    }
    Ok(None)
}

/// Not the fork's: the side edge at the corner's vertex of an End whose rail's end was last
/// looked for on `looked_on` (on the rail's face F). The rail's end is looked for on the side
/// edge continued past its far end (across a seam's vertex, a rolled edge or the end face's
/// tangent run-on), and a rail that misses the side edge without running past that end is
/// recorded on the last edge looked on. The edge use on F of F's one other edge at the vertex
/// then; `looked_on` where its edge meets the vertex, or where F has no single other edge
/// there.
///
/// # Errors
/// Those of the topology walks.
fn side_edgeuse_at_vertex(
    target: &Brep,
    corner: &FilletCorner,
    looked_on: EdgeuseId,
) -> Result<EdgeuseId> {
    let Some(vertex) = corner.vertex else {
        return Ok(looked_on);
    };
    let edge = edge_of(target, looked_on)?;
    if edge::start_vertex(target, edge)? == Some(vertex)
        || edge::end_vertex(target, edge)? == Some(vertex)
    {
        return Ok(looked_on);
    }
    let Some(rail_face) = eu1::face(target, looked_on)? else {
        return Ok(looked_on);
    };
    let blended = match corner.solver_eus.as_deref().and_then(<[_]>::first) {
        Some(&fil_eu) => Some(edge_of(target, fil_eu)?),
        None => None,
    };
    let mut found = None;
    for e in vertex::edges(target, vertex, None)? {
        if Some(e) == blended {
            continue;
        }
        let Some(on_f) = edge::edgeuse_of_face(target, e, Some(rail_face))? else {
            continue;
        };
        if found.is_some() {
            return Ok(looked_on);
        }
        found = Some(on_f);
    }
    Ok(found.unwrap_or(looked_on))
}

/// The fork's `SmBlendCorner::SideEdgeChainTo` (63c7962): the side edge at the corner's
/// vertex continued across seams' vertices ([`side_edgeuse_across_seam_vertex`]) up to
/// `last`, the side edge use the rail's end was last looked for on: its edge uses in order
/// from the vertex (`last` alone when it meets the vertex), walked back from `last`, each
/// step across the end of the edge that continues one not yet taken.
///
/// # Errors
/// `SM_ERR` when a step finds no continuation, or past [`SIDE_EDGE_CHAIN_STEPS`] steps;
/// `SM_ERR_NULL_POINTER` without an edge; those of the continuation.
pub fn side_edge_chain_to(
    k: &Kernel,
    target: &mut Brep,
    corner: &FilletCorner,
    last: EdgeuseId,
) -> Result<Vec<EdgeuseId>> {
    let tol_deg = rad_to_deg(corner.tangency_tol_radians);
    let first_edge = edge_of(target, last)?;
    let first_ends = [
        edge::start_vertex(target, first_edge)?,
        edge::end_vertex(target, first_edge)?,
    ];
    if first_ends.contains(&corner.vertex) {
        return Ok(vec![last]);
    }
    let mut past_bound = false;
    for start_end in first_ends.into_iter().flatten() {
        let Some(first_prev) =
            side_edgeuse_across_seam_or_split_vertex(k, target, last, start_end, tol_deg)?
        else {
            continue;
        };
        let mut back = vec![last, first_prev];
        let mut curr = first_prev;
        let mut steps = 1usize;
        while steps < SIDE_EDGE_CHAIN_STEPS {
            let e = edge_of(target, curr)?;
            let ends = [edge::start_vertex(target, e)?, edge::end_vertex(target, e)?];
            if ends.contains(&corner.vertex) {
                back.reverse();
                return Ok(back);
            }
            let mut prev = None;
            for end in ends.into_iter().flatten() {
                if prev.is_some() {
                    break;
                }
                let Some(x) =
                    side_edgeuse_across_seam_or_split_vertex(k, target, curr, end, tol_deg)?
                else {
                    continue;
                };
                let x_edge = eu1::edge(target, x)?;
                let mut taken = false;
                for &b in &back {
                    taken = taken || eu1::edge(target, b)? == x_edge;
                }
                if !taken {
                    prev = Some(x);
                }
            }
            let Some(prev) = prev else {
                break;
            };
            back.push(prev);
            curr = prev;
            steps += 1;
        }
        if steps >= SIDE_EDGE_CHAIN_STEPS {
            past_bound = true;
        }
    }
    if past_bound {
        Err(SolidError::blend(
            OP,
            BlendFailure::SideEdgeChainPastBound {
                steps: SIDE_EDGE_CHAIN_STEPS,
            },
        ))
    } else {
        Err(unbuildable(OP, CornerStep::EndSideEdgeChainBroken))
    }
}

/// The fork's comment of a concave round's mixed End whose rail passes over the side
/// edge of the other convexity (`RefuseEndOverflowingSideEdge`, 54a4ee7), naming `fit`.
#[must_use]
pub fn describe_end_overflowing_side_edge(fit: f64) -> String {
    format!(
        "Fillet Error: the round's contact line passes over its side edge where the round ends on a face (the round would run on past that face, adding material over it): a radius below {} fits",
        c_general(fit, 0, 6)
    )
}

/// The fork's `SmBlendCorner::RefuseEndOverflowingSideEdge` (54a4ee7, 63c7962): a concave
/// round's End of mixed convexity whose rail misses the side edge E of the other convexity
/// (the rail passes over it) is refused, naming the largest radius whose rail still ends
/// on E: the most, over E's pieces `side_eus` (E from the vertex on, continued across
/// seams' vertices), of the radius of the ball touching F on E that also touches G
/// (`ball_touching_at`), found by golden section over each piece's interval (at most 200
/// steps), less the part's own tolerance (the bound is open).
///
/// # Errors
/// `SM_ERR_NULL_POINTER` without a piece, its edge or curve; those of the evaluations and
/// `ball_touching_at`.
#[allow(clippy::too_many_arguments)]
fn refuse_end_overflowing_side_edge(
    k: &Kernel,
    target: &Brep,
    solvers: &dyn SweptSolvers,
    fil_eu: EdgeuseId,
    side_eus: &[EdgeuseId],
    other_face: FaceId,
) -> Result<EndRefusal> {
    let mut most: f64 = 0.0;
    for &side_eu in side_eus {
        let side_edge = edge_of(target, side_eu)?;
        let curve = curve_of(target, side_edge)?;
        let ivl = edge::interval(target, side_edge)?;
        let rho = |t: f64| -> Result<f64> {
            let p = curve.evaluate_point(k, t)?;
            let (_, _, rho) = ball_touching_at(k, target, solvers, fil_eu, side_eu, other_face, p)?;
            Ok(rho)
        };
        let gold = 0.5 * (5.0_f64.sqrt() - 1.0);
        let mut a = ivl.min();
        let mut b = ivl.max();
        let mut c = b - gold * (b - a);
        let mut d = a + gold * (b - a);
        let mut at_c = rho(c)?;
        let mut at_d = rho(d)?;
        let mut it = 0;
        while it < 200 && b - a > EFF_ZERO * (1.0 + ivl.length()) {
            if at_c >= at_d {
                b = d;
                d = c;
                at_d = at_c;
                c = b - gold * (b - a);
                at_c = rho(c)?;
            } else {
                a = c;
                c = d;
                at_c = at_d;
                d = a + gold * (b - a);
                at_d = rho(d)?;
            }
            it += 1;
        }
        let piece_most = rho(0.5 * (a + b))?;
        most = most.max(piece_most);
    }
    // the margin under the open bound: the part's own tolerance (the input's)
    let fit = (most - target.tolerance()).max(0.0);
    Ok(EndRefusal {
        comment: describe_end_overflowing_side_edge(fit),
        fit,
        edge: eu1::edge(target, fil_eu)?,
        reason: Some(crate::blend::fillet_executive::NoRoomReason::EndOverflowsSideEdge),
        narrow_end_face: None,
    })
}

/// The comment of an End on its end face whose contact line passes over that face
/// ([`largest_ball_ending_on_end_face`]; not the fork's), naming `fit`.
#[must_use]
pub fn describe_end_passing_over_end_face(fit: f64) -> String {
    format!(
        "Fillet Error: the round's contact line passes over the face the round ends on (that face falls away under the round, which would run on past it, adding material over it): a radius below {} fits",
        c_general(fit, 0, 6)
    )
}

/// The ball touching the rail's face at a point of an end face's crossing with it, and the
/// round's other face, as [`largest_ball_ending_on_end_face`] judges it.
enum CrossingBall {
    /// Its radius, below the round's and the margin.
    Radius(f64),
    /// As large as the round and the margin, or larger: the round's rail reaches the crossing.
    Reaches,
    /// The point lies on the other face: the crossing is back on the blended edge.
    OnOtherFace,
    /// Not solved.
    Unknown,
}

/// The most steps [`largest_ball_ending_on_end_face`] walks along the end face's surface on
/// a rail's face: a forty-eighth of the blended edge's length each, so twice that length.
const END_FACE_WALK_STEPS: usize = 96;

/// The most steps of each solve of [`largest_ball_ending_on_end_face`]: its point on two
/// surfaces (a Newton step on their tangent planes each), the bisection to the rail's
/// face's boundary, and the golden section about its largest ball (0.618^60 is 3e-13 of
/// two steps of the walk).
const END_FACE_SOLVE_STEPS: usize = 60;

/// Not the fork's (SolidCraft #19454): why an End on its end face E was not built, asked
/// only after its vertices or its edges failed. Its rail on a face F of the blended edge
/// ends where it crosses E's surface, continued or as it is
/// (`FilletBrep::calc_rail_int_end_surface`). The ball of the round that touches F there
/// touches F on the curve C in which E's surface crosses F, which leaves the corner's vertex
/// along the blended edge's side: the side edge between F and E run on past the vertex. So
/// the rail of a round of radius r ends on E's surface only where a ball touching F on C,
/// and the round's other face G, has radius r. Where E falls away under the round (a ridge
/// between G and E, E the shallower), those balls stay small: the largest of them, over C
/// as far as it lies on F, is the largest round whose rail still ends on E. A larger round
/// passes over E whole, and no section of E ends it.
///
/// C is walked from the vertex in steps of a forty-eighth of the blended edge's length, at
/// most [`END_FACE_WALK_STEPS`], each point solved on both surfaces. A rail is judged only
/// where the walk comes to C's end on F: C leaves F across F's rim (the last point on F found
/// by bisection, and classified on the rim) or comes back onto the blended edge. Where the
/// ball at a point is the round's (its rail does end on E), the steps run out, or a solve
/// fails inside F, the walk has not seen all of C and its largest ball so far is no bound:
/// nothing is judged of that rail. The largest ball walked is refined by golden section over
/// the two steps about it, on points of F only. Between the points walked the ball is not
/// enclosed: a larger ball between two of them, away from the largest walked, is not seen,
/// which can only make the size named smaller than the largest that ends on E.
///
/// With `missed`, only a rail is judged for which the corner's vertices' own search, run
/// again here (the rail curve's crossings with that surface, `rail_crossing_nearest`), finds
/// no end on E's surface: that the round's rail misses E is then that search's finding, not
/// this walk's, and not a status another failure may have left.
///
/// `Some(largest)` of a constant round where a rail's largest ball is smaller than the round
/// and `margin` together (a round within `margin` of that ball ends on E only where its rail
/// does, so it is judged with the larger ones): the least over the rails judged. `None` where
/// nothing is judged: not an End on its end face, capped at a smooth vertex, a solver whose
/// offsets change along the blend or differ, or no rail judged whose balls all stay below
/// that.
///
/// Since it is asked only on the failure path, an End that builds is never refused by it.
///
/// # Errors
/// `SM_ERR_NULL_POINTER` without the solver's edge uses, surfaces or the faces' surfaces;
/// those of the topology walks, the classification and the evaluations. A solve that fails
/// ends its rail's walk.
#[allow(clippy::too_many_lines)] // one judgement: the lookups, the walk, the two refinements
pub fn largest_ball_ending_on_end_face(
    k: &Kernel,
    target: &mut Brep,
    pseudo: &FilletBrep,
    corner: &FilletCorner,
    solvers: &dyn SweptSolvers,
    extended_surfaces: &std::collections::BTreeMap<FaceId, crate::surface::surface::Surface>,
    margin: f64,
    missed: bool,
) -> Result<Option<f64>> {
    if !corner
        .blend
        .is_some_and(super::BlendCorner::is_end_on_end_face)
        || corner.end_cap.is_some()
    {
        return Ok(None);
    }
    let (Some(vertex), Some(&fil_eu)) = (
        corner.filleted_vertex(),
        corner.solver_eus.as_deref().and_then(<[_]>::first),
    ) else {
        return Ok(None);
    };
    let Some(fil_edge) = eu1::edge(target, fil_eu)? else {
        return Ok(None);
    };
    let Some(edge_curve) = edge::curve(target, fil_edge)?.cloned() else {
        return Ok(None);
    };
    let start = vertex::point(target, vertex)?;
    // the blended edge: its length (a polygon of sixteen chords) and its way from the vertex
    let ivl = edge::interval(target, fil_edge)?;
    let mut length = 0.0;
    let mut previous = edge_curve.evaluate_point(k, ivl.min())?;
    let first = previous;
    for i in 1..=16 {
        let at = edge_curve.evaluate_point(k, ivl.evaluate(f64::from(i) / 16.0))?;
        length += at.distance(previous);
        previous = at;
    }
    if length <= 0.0 {
        return Ok(None);
    }
    let from_start = first.distance(start) <= previous.distance(start);
    let inward = edge_curve.evaluate_point(
        k,
        ivl.evaluate(if from_start { 1.0e-3 } else { 1.0 - 1.0e-3 }),
    )? - start;
    let step = length / 48.0;
    let tol = 1.0e-3 * target.tolerance();

    let mut fit: Option<f64> = None;
    for &fv in &corner.vertices {
        if pseudo.fillet_vertex(fv)?.fillet_vertex_type() != FilletVertexType::RailXExtendedEdgeuse
        {
            continue;
        }
        // the end rib at this rail end and its rail, its geometry and solver
        let mut rib = None;
        let mut rail = None;
        for e in vertex::edges(pseudo.brep(), fv, None)? {
            let edge_type = pseudo.fillet_edge(e)?.fillet_edge_type();
            if edge_type == FilletEdgeType::FilletXSideFace && rib.is_none() {
                rib = Some(e);
            } else if edge_type == FilletEdgeType::Rail && rail.is_none() {
                rail = Some(e);
            }
        }
        let Some(rib) = rib else {
            continue;
        };
        let geom = match eu1::primary_edgeuse(pseudo.brep(), rib)? {
            Some(eu) => pseudo.fillet_edgeuse(eu)?.fillet_geom(),
            None => None,
        };
        let Some(geom) = geom else {
            continue;
        };
        let Some(solver) = pseudo.geom(geom)?.fillet_solver() else {
            continue;
        };
        // a round: one fixed offset on both sides
        let Some(offsets) = solvers.constant_offsets(solver)? else {
            continue;
        };
        let side = pseudo.rail_index_of_vertex(geom, Some(fv))?;
        let other = usize::from(side == 0);
        // the rail index is 0 or 1
        let [o0, o1] = offsets;
        let (radius, other_radius) = if side == 0 { (o0, o1) } else { (o1, o0) };
        let (radius, other_radius) = (radius.abs(), other_radius.abs());
        if radius <= 0.0 || (radius - other_radius).abs() > EFF_ZERO * (1.0 + radius) {
            continue;
        }
        let fs = solvers.solver(solver)?;
        let f_face = face_of(target, solver_edgeuse(fs, side)?)?;
        let g_face = face_of(target, solver_edgeuse(fs, other)?)?;
        let Some(end_face) = pseudo.fillet_edge(rib)?.original_face() else {
            continue;
        };
        if end_face == f_face || end_face == g_face {
            continue;
        }
        let f = solver_surface(fs, side)?
            .surface
            .base_surface()
            .clone_for_evaluation()?;
        // E's surface as the rail's end is looked for on it: continued, or as it is
        let end_surface = match extended_surfaces.get(&end_face) {
            Some(extended) => extended.clone_for_evaluation()?,
            None => target
                .face(end_face)?
                .surface
                .as_ref()
                .ok_or_else(|| face_without_surface(OP, end_face))?
                .clone_for_evaluation()?,
        };
        if missed {
            // the corner's vertices' own search, run again: the rail curve's crossings with
            // E's surface. A rail it finds an end for on E is not judged, nor one without a
            // curve to search
            let Some(rail_curve) = rail.and_then(|e| pseudo.brep().edge(e).ok()?.curve.clone())
            else {
                continue;
            };
            let found = crate::blend::fillet_geom::p4::rail_crossing_nearest(
                k,
                &rail_curve,
                &end_surface,
                start,
                fs.this_approx_tol_3d(),
            )?;
            if found.is_some() {
                continue;
            }
        }
        let f_domain = f.natural_uv_domain_with_nurb(k)?;
        let e_domain = end_surface.natural_uv_domain_with_nurb(k)?;
        let zone = zone_tol3d(k, target.face(f_face)?.tolerance);

        // the point of C nearest `guess`, on F's surface, and C's direction there
        let on_both = |guess: Point3| -> Result<Option<(Point3, Vec3)>> {
            let mut p = guess;
            for _ in 0..END_FACE_SOLVE_STEPS {
                let on_f =
                    f.drop_point::<NoObject>(k, p, &f_domain, &DropPointOptions::default())?;
                let on_e = end_surface.drop_point::<NoObject>(
                    k,
                    p,
                    &e_domain,
                    &DropPointOptions::default(),
                )?;
                if !on_f.success || !on_e.success {
                    return Ok(None);
                }
                let a = f.evaluate_point(k, on_f.result_uv)?;
                let b = end_surface.evaluate_point(k, on_e.result_uv)?;
                let n_f = f.evaluate_normal(k, on_f.result_uv, Side::Left, Side::Left)?;
                let n_e = end_surface.evaluate_normal(k, on_e.result_uv, Side::Left, Side::Left)?;
                let along = n_f.cross(n_e);
                if a.distance(p) <= tol && b.distance(p) <= tol {
                    return Ok(Some((a, along)));
                }
                // the point of both tangent planes nearest p
                let c = n_f.dot(n_e);
                let det = 1.0 - c * c;
                if det <= EFF_ZERO {
                    return Ok(None);
                }
                let to_f = (a - p).dot(n_f);
                let to_e = (b - p).dot(n_e);
                p = p + n_f * ((to_f - c * to_e) / det) + n_e * ((to_e - c * to_f) / det);
            }
            Ok(None)
        };
        // where a point of F's surface lies on the face F: `None` off it, `Some(true)` on
        // its rim (an edge or a vertex of it), `Some(false)` inside it
        let on_f_face = |target: &mut Brep, p: Point3| -> Result<Option<bool>> {
            let mut class = PointClassification::new(zone);
            point_3d_classify(
                k,
                target,
                f_face,
                p,
                zone,
                true,
                &mut class,
                Point3dClassifyOptions::default(),
            )?;
            Ok(match class.point_class() {
                PointClassType::Face => Some(false),
                PointClassType::Edge | PointClassType::Edgeuse | PointClassType::Vertex => {
                    Some(true)
                }
                _ => None,
            })
        };
        // the ball touching F at a point of C and G, judged up to the round's and the margin
        let most_judged = radius + margin;
        let ball = |target: &Brep, p: Point3| -> Result<CrossingBall> {
            match ball_touching_on(k, target, fs, side, g_face, p, Some(most_judged)) {
                Ok((true, _, _)) => Ok(CrossingBall::OnOtherFace),
                Ok((false, false, _)) => Ok(CrossingBall::Reaches),
                Ok((false, true, rho)) => Ok(CrossingBall::Radius(rho)),
                Err(e) if e.is_unported_or_cancelled() => Err(e),
                Err(_) => Ok(CrossingBall::Unknown),
            }
        };

        let Some((mut p, along)) = on_both(start)? else {
            continue;
        };
        let Some((_, mut d)) = along.length_and_unit() else {
            continue;
        };
        if d.dot(inward) < 0.0 {
            d *= -1.0;
        }
        let mut walked = vec![(p, 0.0_f64)];
        // how the walk stopped: the round's rail reaches C; or C came to its end on F
        let mut reached = false;
        let mut ended = false;
        // the step that left F, or that no point of C was solved at
        let mut left: Option<Point3> = None;
        for _ in 0..END_FACE_WALK_STEPS {
            let ahead = p + d * step;
            let Some((q, along)) = on_both(ahead)? else {
                left = Some(ahead);
                break;
            };
            if on_f_face(target, q)?.is_none() {
                left = Some(q);
                break;
            }
            match ball(target, q)? {
                CrossingBall::Reaches => {
                    reached = true;
                    break;
                }
                CrossingBall::OnOtherFace => {
                    ended = true;
                    break;
                }
                CrossingBall::Unknown => break,
                CrossingBall::Radius(rho) => walked.push((q, rho)),
            }
            let Some((_, mut u)) = along.length_and_unit() else {
                break;
            };
            if u.dot(d) < 0.0 {
                u *= -1.0;
            }
            p = q;
            d = u;
        }
        if reached {
            continue;
        }
        // the last point of C on F before the step past it. C ends there only where that
        // point lies on F's rim: a step that no point was solved at inside F shows nothing
        if let Some(off) = left {
            let (mut lo, mut hi) = (0.0_f64, 1.0_f64);
            let mut last = None;
            for _ in 0..END_FACE_SOLVE_STEPS {
                let mid = 0.5 * (lo + hi);
                let on = match on_both(p + (off - p) * mid)? {
                    Some((q, _)) => on_f_face(target, q)?.map(|rim| (q, rim)),
                    None => None,
                };
                if on.is_some() {
                    lo = mid;
                    last = on;
                } else {
                    hi = mid;
                }
            }
            match last {
                Some((q, rim)) => match ball(target, q)? {
                    CrossingBall::Reaches => continue,
                    CrossingBall::Radius(rho) => {
                        walked.push((q, rho));
                        ended = rim;
                    }
                    CrossingBall::OnOtherFace => ended = true,
                    CrossingBall::Unknown => {}
                },
                // no point of C past the last one walked: it is C's end where it is on the rim
                None => ended = on_f_face(target, p)? == Some(true),
            }
        }
        // a walk that ran out of steps, or stopped inside F, has not seen all of C: its
        // largest ball so far bounds nothing
        if !ended || walked.len() < 2 {
            continue;
        }
        let mut at = 0;
        let mut most = 0.0;
        for (i, &(_, rho)) in walked.iter().enumerate() {
            if rho > most {
                most = rho;
                at = i;
            }
        }
        // an inner largest ball: golden section over the two chords about it
        if let (Some(&(before, _)), Some(&(here, _)), Some(&(after, _))) = (
            at.checked_sub(1).and_then(|i| walked.get(i)),
            walked.get(at),
            walked.get(at + 1),
        ) {
            // (a probe off F, or with no ball solved, ends the search and adds nothing; a
            // probe whose ball is the round's is kept whatever the other probe gives)
            let probe_reaches = std::cell::Cell::new(false);
            let rho_at = |target: &mut Brep, x: f64| -> Result<Option<f64>> {
                let guess = if x < 0.0 {
                    here + (before - here) * -x
                } else {
                    here + (after - here) * x
                };
                let Some((q, _)) = on_both(guess)? else {
                    return Ok(None);
                };
                if on_f_face(target, q)?.is_none() {
                    return Ok(None);
                }
                Ok(match ball(target, q)? {
                    CrossingBall::Reaches => {
                        probe_reaches.set(true);
                        Some(most_judged)
                    }
                    CrossingBall::Radius(rho) => Some(rho),
                    CrossingBall::OnOtherFace | CrossingBall::Unknown => None,
                })
            };
            let gold = 0.5 * (5.0_f64.sqrt() - 1.0);
            let (mut a, mut b) = (-1.0_f64, 1.0_f64);
            let mut c = b - gold * (b - a);
            let mut e = a + gold * (b - a);
            let (mut at_c, mut at_e) = (rho_at(target, c)?, rho_at(target, e)?);
            for _ in 0..END_FACE_SOLVE_STEPS {
                let (Some(rho_c), Some(rho_e)) = (at_c, at_e) else {
                    break;
                };
                most = most.max(rho_c).max(rho_e);
                if rho_c >= rho_e {
                    b = e;
                    e = c;
                    at_e = at_c;
                    c = b - gold * (b - a);
                    at_c = rho_at(target, c)?;
                } else {
                    a = c;
                    c = e;
                    at_c = at_e;
                    e = a + gold * (b - a);
                    at_e = rho_at(target, e)?;
                }
            }
            // the round's rail reaches C at a probe: nothing is judged of this rail
            if probe_reaches.get() {
                continue;
            }
        }
        if most >= most_judged {
            continue;
        }
        fit = Some(fit.map_or(most, |least| least.min(most)));
    }
    Ok(fit)
}

/// Not the fork's (SolidCraft #27668): whether `rib` is the end rib of a convex blend's End
/// of mixed convexity one of whose rails was found past its side edge (on the edge's line
/// continued, off the edge by more than the corner's tolerance) at a point inside the
/// body's material: the rail's face stopped short of the end face there (a second wall
/// hangs from it), and the rail ran on into that wall. A rail past its side edge outside
/// the body (past the face's far edge) is not this.
///
/// # Errors
/// `SM_ERR_NULL_POINTER` without blended edge use, edge or curve; those of the concavity
/// test, the drop and the classification.
fn mixed_end_rail_in_material(
    k: &Kernel,
    target: &mut Brep,
    pseudo: &FilletBrep,
    corner: &FilletCorner,
    rib: EdgeId,
) -> Result<bool> {
    if pseudo.fillet_edge(rib)?.fillet_edge_type() != FilletEdgeType::FilletXSideFace {
        return Ok(false);
    }
    let fil_eu = corner
        .solver_eus
        .as_ref()
        .and_then(|eus| eus.first().copied())
        .ok_or_else(|| filleted_eus_not_given(corner))?;
    let fil_edge = edge_of(target, fil_eu)?;
    if is_concave_edge(k, target, fil_edge)? {
        return Ok(false);
    }
    let (start_fv, end_fv) = edge_ends(pseudo, rib)?;
    for fv in [start_fv, end_fv] {
        let record = pseudo.fillet_vertex(fv)?;
        if !record.is_processed() || record.point_class() != PointClassType::Edgeuse {
            continue;
        }
        let Some(EntityRef::Edgeuse(side_eu)) = record.point_class_object() else {
            continue;
        };
        let point = pseudo.vertex_point(fv)?;
        let side_edge = edge_of(target, side_eu)?;
        let on_side = curve_of(target, side_edge)?.drop_point(
            k,
            &edge::interval(target, side_edge)?,
            point,
            None,
            BIG_DOUBLE,
            None,
            SolverOperation::Minimize,
        )?;
        if on_side.success && on_side.distance <= corner.approx_tol_3d {
            continue;
        }
        if crate::blend::fillet_overflow::in_material(k, target, point)?.0 {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The fork's `SmBlendCorner::RefuseEndPastSideEdge` (41a39ec): an End whose rail runs
/// past its side edge's far end P, refused naming the radius at which the rail reaches P.
/// `None` where the rail does not run past P.
///
/// # Errors
/// Those of `radius_reaching_side_edge_end`.
#[allow(clippy::too_many_arguments)]
fn end_refusal_past_side_edge(
    k: &Kernel,
    target: &Brep,
    corner: &FilletCorner,
    solvers: &dyn SweptSolvers,
    fil_eu: EdgeuseId,
    side_eu: EdgeuseId,
    other_face: FaceId,
) -> Result<Option<EndRefusal>> {
    let (past, fit) =
        radius_reaching_side_edge_end(k, target, corner, solvers, fil_eu, side_eu, other_face)?;
    if !past {
        return Ok(None);
    }
    let fil_faces = [face_of(target, fil_eu)?, radial_face(target, fil_eu)?];
    Ok(Some(EndRefusal {
        comment: describe_end_past_side_edge(fit),
        fit,
        edge: eu1::edge(target, fil_eu)?,
        reason: None,
        narrow_end_face: [face_of(target, side_eu)?, radial_face(target, side_eu)?]
            .into_iter()
            .find(|f| !fil_faces.contains(f)),
    }))
}

/// [`end_refusal_past_side_edge`] as an error where the rail does not run past P.
///
/// # Errors
/// `SM_ERR` when the rail does not run past P; those of `radius_reaching_side_edge_end`.
#[allow(clippy::too_many_arguments)]
fn refuse_end_past_side_edge(
    k: &Kernel,
    target: &Brep,
    corner: &FilletCorner,
    solvers: &dyn SweptSolvers,
    fil_eu: EdgeuseId,
    side_eu: EdgeuseId,
    other_face: FaceId,
) -> Result<EndRefusal> {
    end_refusal_past_side_edge(k, target, corner, solvers, fil_eu, side_eu, other_face)?
        .ok_or_else(|| unbuildable(OP, CornerStep::EndRailNotPastSideEdge))
}

/// Not the fork's (SolidCraft #37670): a Mitre Turn of two blends at a vertex of three edges
/// whose rail on the face it shares with the side edge (the third edge, unblended) runs past
/// that edge's far end P. The rail's end there is not on the side edge, and the mitre has no
/// single side face to end on: past P the round's end is cut partly by the side edge's other
/// face and partly by the faces beyond P (a box's upright edge rounded with the lower edge of
/// a chamfer narrower than the radius, the rail on the side face running on past the chamfer
/// onto the top). Judged as an End whose rail runs past its side edge is
/// ([`end_refusal_past_side_edge`]): the refusal such an End would take, naming the largest
/// radius whose rail still reaches P, the least over the two blends, with the reason
/// [`crate::blend::fillet_executive::NoRoomReason::EndOverflowsSideEdge`]. The session notes
/// the Turn's blends as crossing past the side edge's end where this is `Some` once its
/// edges are calculated (`note_turn_crossing_past_side_edge`). `None` where the
/// corner is no such Turn, where every rail end the corner placed on the side edge lies on
/// it within the corner's tolerance (a rail end found past P on an edge beyond, across a
/// seam or a tangent run-on, is on that edge and is kept), or where no blend's rail runs
/// past P.
///
/// # Errors
/// Those of the topology lookups, the drops on the side edge and
/// `radius_reaching_side_edge_end`.
pub fn turn_refusal_past_side_edge(
    k: &Kernel,
    target: &Brep,
    pseudo: &FilletBrep,
    corner: &FilletCorner,
    solvers: &dyn SweptSolvers,
) -> Result<Option<EndRefusal>> {
    let Some(blend) = corner.blend else {
        return Ok(None);
    };
    if !blend.is_mitre_turn(corner.all_eus.as_deref()) {
        return Ok(None);
    }
    let (Some(solver_eus), Some(all_eus)) =
        (corner.solver_eus.as_deref(), corner.all_eus.as_deref())
    else {
        return Ok(None);
    };
    let [first_eu, second_eu] = solver_eus else {
        return Ok(None);
    };
    let blended = [edge_of(target, *first_eu)?, edge_of(target, *second_eu)?];
    let mut side = None;
    for &eu in all_eus {
        if !blended.contains(&edge_of(target, eu)?) {
            if side.is_some() {
                return Ok(None);
            }
            side = Some(eu);
        }
    }
    let Some(side_eu) = side else {
        return Ok(None);
    };
    let side_edge = edge_of(target, side_eu)?;
    if edge::is_closed(target, side_edge)? {
        return Ok(None);
    }
    // a rail end the corner placed on the side edge's line past P
    let curve = curve_of(target, side_edge)?;
    let interval = edge::interval(target, side_edge)?;
    let mut off = false;
    for &fv in &corner.vertices {
        let record = pseudo.fillet_vertex(fv)?;
        if record.point_class() != PointClassType::Edgeuse || !record.is_processed() {
            continue;
        }
        let Some(EntityRef::Edgeuse(on)) = record.point_class_object() else {
            continue;
        };
        if edge_of(target, on)? != side_edge {
            continue;
        }
        let point = pseudo.vertex_point(fv)?;
        let on_side = curve.drop_point(
            k,
            &interval,
            point,
            None,
            BIG_DOUBLE,
            None,
            SolverOperation::Minimize,
        )?;
        if !on_side.success || on_side.distance > corner.approx_tol_3d {
            off = true;
        }
    }
    if !off {
        return Ok(None);
    }
    let side_faces = [face_of(target, side_eu)?, radial_face(target, side_eu)?];
    let mut least: Option<(f64, EdgeId)> = None;
    for (&fil_eu, &edge) in solver_eus.iter().zip(&blended) {
        let fil_faces = [face_of(target, fil_eu)?, radial_face(target, fil_eu)?];
        // the rail's face F is the blend's face that the side edge bounds; G its other face
        let other_face = match (
            side_faces.contains(&fil_faces[0]),
            side_faces.contains(&fil_faces[1]),
        ) {
            (true, false) => fil_faces[1],
            (false, true) => fil_faces[0],
            _ => continue,
        };
        let (past, fit) =
            radius_reaching_side_edge_end(k, target, corner, solvers, fil_eu, side_eu, other_face)?;
        if past && least.is_none_or(|(l, _)| fit < l) {
            least = Some((fit, edge));
        }
    }
    Ok(least.map(|(fit, edge)| EndRefusal {
        comment: describe_end_past_side_edge(fit),
        fit,
        edge: Some(edge),
        reason: Some(crate::blend::fillet_executive::NoRoomReason::EndOverflowsSideEdge),
        narrow_end_face: None,
    }))
}

/// The fork's `SmBlendCorner::FitOfEndPastSideEdges` (41a39ec): before the corner is
/// built, at an End on its end face of a constant round (`const_radius`: the solver's
/// type is `SM_FS_CONST_RADIUS` or `SM_FS_CONST_RADIUS_ASSISTED`), the least radius at
/// which a rail reaches its side edge's far end, over the side edges the rail at the
/// round's radius runs past; with the blended edge. Side edges of the other convexity or
/// tangent at the vertex, and a closed side edge, are not sized.
///
/// # Errors
/// `SM_ERR_NULL_POINTER` without solver, side edge use or other face; those of the
/// convexity, tangency and ball computations.
pub fn fit_of_end_past_side_edges(
    k: &Kernel,
    target: &mut Brep,
    corner: &FilletCorner,
    solvers: &dyn SweptSolvers,
    const_radius: impl FnOnce() -> Result<bool>,
) -> Result<Option<(f64, EdgeId)>> {
    let on_end_face = corner
        .blend
        .is_some_and(super::BlendCorner::is_end_on_end_face);
    let (Some(solver_eus), Some(all_eus)) =
        (corner.solver_eus.as_deref(), corner.all_eus.as_deref())
    else {
        return Ok(None);
    };
    let (true, &[fil_eu]) = (on_end_face, solver_eus) else {
        return Ok(None);
    };
    solvers.solver_of_edgeuse(fil_eu)?;
    if !const_radius()? {
        return Ok(None);
    }
    let Some(fil) = all_eus.iter().position(|&eu| eu == fil_eu) else {
        return Ok(None);
    };
    // the ring from the blended edge use: its neighbours, of at least three
    let mut ring = all_eus.to_vec();
    ring.rotate_left(fil);
    let &[_, next, .., prev] = ring.as_slice() else {
        return Ok(None);
    };
    let eus = [prev, next];
    if eus[0] == eus[1] {
        return Ok(None);
    }
    let vertex = corner_vertex(corner)?;
    let tan_tol_deg = rad_to_deg(corner.tangency_tol_radians);
    for &eu in &eus {
        if !same_convexity_edges(k, target, fil_eu, eu, vertex)?
            || check_tangential_edgeuse_at_vertex(k, target, eu, vertex, tan_tol_deg)?
        {
            return Ok(None);
        }
    }
    let mut found: Option<(f64, EdgeId)> = None;
    for &eu in &eus {
        let side_eu = find_side_edgeuse(target, fil_eu, eu)?.ok_or_else(|| {
            SolidError::blend(
                OP,
                BlendFailure::CornerShapeNotBuilt(CornerShape::RingEdgesShareNoFace),
            )
        })?;
        let side_faces = [face_of(target, side_eu)?, radial_face(target, side_eu)?];
        let mut other_face = face_of(target, fil_eu)?;
        if side_faces.contains(&other_face) {
            other_face = radial_face(target, fil_eu)?;
        }
        let (past, fit) =
            radius_reaching_side_edge_end(k, target, corner, solvers, fil_eu, side_eu, other_face)?;
        // Not the fork's: past an end face that runs on tangentially the global merge cuts
        // the round (`end_face_runs_on_past_side_edge`), so the rail's run past is no reason
        // to refuse.
        let fil_faces = [face_of(target, fil_eu)?, radial_face(target, fil_eu)?];
        let rail = rail_face(fil_faces, side_faces);
        if past && end_face_runs_on_past_side_edge(k, target, corner, side_eu, rail)? {
            continue;
        }
        // Not the fork's (#15767): past a tangent edge of the rail's face the rail rolls on
        // onto the face beyond (`rail_rolls_on_past_side_edge`)
        if past && rail_rolls_on_past_side_edge(k, target, corner, side_eu, rail)? {
            continue;
        }
        if past && found.is_none_or(|(least, _)| fit < least) {
            found = Some((fit, edge_of(target, fil_eu)?));
        }
    }
    Ok(found)
}

/// Not the fork's (#2406): the edge of side face `face` the rail's end (`rail_end`,
/// classified `on` the face) lies on, when that edge runs through the corner's vertex
/// and lies on the cap's plane `cap` from the rail's end to the vertex (three points
/// between them within the corner's approximation tolerance): the cap's edge on the face
/// is then that edge.
///
/// # Errors
/// `SM_ERR_NULL_POINTER` without vertex or curve; those of the drops and evaluations.
fn side_edge_in_cap(
    k: &Kernel,
    target: &Brep,
    corner: &FilletCorner,
    face: FaceId,
    on: &PointClassification<EntityRef>,
    rail_end: Point3,
    cap: &crate::surface::surface::Surface,
) -> Result<Option<EdgeId>> {
    let side = match (on.point_class(), on.object()) {
        (PointClassType::Edge, Some(EntityRef::Edge(e))) => e,
        (PointClassType::Edge | PointClassType::Edgeuse, Some(EntityRef::Edgeuse(eu))) => {
            edge_of(target, eu)?
        }
        _ => return Ok(None),
    };
    let vertex = corner_vertex(corner)?;
    let at_start = edge::start_vertex(target, side)? == Some(vertex);
    if !at_start && edge::end_vertex(target, side)? != Some(vertex) {
        return Ok(None);
    }
    if !edge::faces(target, side, None)?.contains(&face) {
        return Ok(None);
    }
    let curve = curve_of(target, side)?;
    let interval = edge::interval(target, side)?;
    let dropped = curve.drop_point(
        k,
        &interval,
        rail_end,
        None,
        BIG_DOUBLE,
        None,
        SolverOperation::Minimize,
    )?;
    if !dropped.success || dropped.distance > corner.approx_tol_3d {
        return Ok(None);
    }
    let at_vertex = if at_start {
        interval.min()
    } else {
        interval.max()
    };
    let domain = cap.natural_uv_domain_with_nurb(k)?;
    for s in [0.25, 0.5, 0.75] {
        let t = dropped.parameter + (at_vertex - dropped.parameter) * s;
        let p = curve.evaluate_point(k, t)?;
        let foot = cap.drop_point::<NoObject>(k, p, &domain, &DropPointOptions::default())?;
        if !foot.success || foot.gap > corner.approx_tol_3d {
            return Ok(None);
        }
    }
    Ok(Some(side))
}

/// Newton steps of [`rail_end_on_surfaces`].
const RAIL_END_STEPS: usize = 32;

/// Not the fork's: the End's rail end on F solved on the faces themselves. The point p of
/// `f` (F's surface) on the End's plane (through `origin`, square to `normal`) where the
/// ball touches F: its centre c = p + `f_offset` `N_F(p)` lies `g_offset` from `g` (the
/// other face's surface) along G's normal, (c - q) . `N_G(q)` = `g_offset` with q c's foot on
/// G.
/// Both offsets are signed, as the solver offsets its surfaces (along the base surface's
/// normal), so the root with the centre on G's other side does not solve this system.
///
/// Newton's method on p's (u, v) from the foot p0 of `start` (the rail curve's crossing with
/// the plane, which approximates p), at most [`RAIL_END_STEPS`] steps, its Jacobian J by
/// forward differences. p is accepted where
/// - both residuals are at most `tol` = min(1e-9 (1 + |`f_offset`| + |`g_offset`|) + 64 eps
///   (|`origin`| + |`start`| + |`f_offset`| + |`g_offset`|), `zone` / 1000): the first term
///   is the solve's target, independent of where the part lies; the second the rounding of
///   the residuals' own arithmetic (eps the machine epsilon); the cap keeps `tol` a
///   thousandth of the zone the point is classified at (`zone`, F's), wherever the part
///   lies and however large the ball. Where rounding keeps the residuals above the cap the
///   solve finds nothing;
/// - the Newton correction from p, J^-1 r mapped onto `f`, is at most `tol` long. To first
///   order that correction is p's distance from the root, however ill-conditioned J is, so
///   a small residual alone (a near-singular J) does not accept p;
/// - p lies at most twice the first correction (plus `tol`) from p0, and at most
///   |`f_offset`| from `start`: Newton's steps from a start that converges shrink
///   quadratically, so their sum is close to the first; a root farther away is another
///   ball's contact, not this rail's.
///
/// `None` (the rail end left as it is) where a step leaves `f`'s domain, a centre does not
/// drop onto `g`, the Jacobian is singular, or the solve settles nowhere acceptable within its
/// steps.
///
/// # Errors
/// Those of the evaluations and drops; [`SolidError::Cancelled`] when the kernel is
/// cancelled.
#[allow(clippy::too_many_arguments)] // the two faces' offsets, the plane and the zone
pub(crate) fn rail_end_on_surfaces(
    k: &Kernel,
    f: &crate::surface::surface::Surface,
    f_offset: f64,
    g: &crate::surface::surface::Surface,
    g_offset: f64,
    origin: Point3,
    normal: Vec3,
    start: Point3,
    zone: f64,
) -> Result<Option<Point3>> {
    let f_domain = f.natural_uv_domain_with_nurb(k)?;
    let g_domain = g.natural_uv_domain_with_nurb(k)?;
    let foot = f.drop_point::<NoObject>(k, start, &f_domain, &DropPointOptions::default())?;
    if !foot.success {
        return Ok(None);
    }
    let offsets = f_offset.abs() + g_offset.abs();
    let tol = (1e-9 * (1.0 + offsets)
        + 64.0 * f64::EPSILON * (origin.length() + start.length() + offsets))
        .min(zone / 1000.0);
    let in_domain = |uv: crate::math::Point2| {
        uv.x >= f_domain.min.x
            && uv.x <= f_domain.max.x
            && uv.y >= f_domain.min.y
            && uv.y <= f_domain.max.y
    };
    // the plane's and the ball's equations at (u, v), and the point
    let residual = |uv: crate::math::Point2| -> Result<Option<(f64, f64, Point3)>> {
        if !in_domain(uv) {
            return Ok(None);
        }
        let p = f.evaluate_point(k, uv)?;
        let n = f.evaluate_normal(k, uv, Side::Left, Side::Left)?;
        let centre = p + n * f_offset;
        let at = g.drop_point::<NoObject>(k, centre, &g_domain, &DropPointOptions::default())?;
        if !at.success {
            return Ok(None);
        }
        let q = g.evaluate_point(k, at.result_uv)?;
        let n_g = g.evaluate_normal(k, at.result_uv, Side::Left, Side::Left)?;
        Ok(Some((
            (p - origin).dot(normal),
            (centre - q).dot(n_g) - g_offset,
            p,
        )))
    };
    let hu = 1e-7 * (f_domain.max.x - f_domain.min.x);
    let hv = 1e-7 * (f_domain.max.y - f_domain.min.y);
    let mut uv = foot.result_uv;
    let p0 = f.evaluate_point(k, uv)?;
    let mut first = None;
    for _ in 0..RAIL_END_STEPS {
        k.check_cancelled(OP)?;
        let Some((r1, r2, p)) = residual(uv)? else {
            return Ok(None);
        };
        let (Some((u1, u2, _)), Some((v1, v2, _))) = (
            residual(crate::math::Point2::new(uv.x + hu, uv.y))?,
            residual(crate::math::Point2::new(uv.x, uv.y + hv))?,
        ) else {
            return Ok(None);
        };
        let (a, b) = ((u1 - r1) / hu, (v1 - r1) / hv);
        let (c, d) = ((u2 - r2) / hu, (v2 - r2) / hv);
        let det = a * d - b * c;
        // a singular (or NaN) Jacobian has no step
        if det.abs().partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater) {
            return Ok(None);
        }
        let next = crate::math::Point2::new(
            uv.x - (d * r1 - b * r2) / det,
            uv.y - (a * r2 - c * r1) / det,
        );
        if !in_domain(next) {
            return Ok(None);
        }
        let step = f.evaluate_point(k, next)?.distance(p);
        let first = *first.get_or_insert(step);
        if r1.abs() <= tol && r2.abs() <= tol && step <= tol {
            let near = p.distance(p0) <= 2.0 * first + tol && p.distance(start) <= f_offset.abs();
            return Ok(near.then_some(p));
        }
        uv = next;
    }
    Ok(None)
}

/// Not the fork's: an End's rail end `point` classified on its side face `face` (F), at F's
/// zone. The rail end is the rail curve's crossing with the End's plane, and the rail is the
/// trace's Hermite approximation of the contact line: its span is accepted by a check at
/// sample points, so the rail end carries no bound and can lie off F's surface by more than
/// F's zone while the ball does touch F there. A rail end off F at F's zone (unknown) is
/// therefore solved on the faces ([`rail_end_on_surfaces`]: the point of F's surface on the
/// plane where the ball touches F, offset from F by the solver's distance on the rail's side
/// and from G, the solver's other side, by its distance there) and that point is classified
/// at F's zone instead. It lies on F's surface, so its class is F's trim boundary's: on F
/// where the ball touches F inside it, unknown where it touches F's surface past its tangent
/// edge (the rail rolled over) or past F's surface. The ball's offsets are the solver's radii
/// times its orientations (signed, as the solver offsets its surfaces), so only a
/// constant-radius solver is solved: one whose offsets change along the blend (constant
/// distance, variable radius) leaves the rail end unknown, as does a solve that finds no
/// point. Unknown is refused, or awaits the rollover, as before.
/// A rail end on F at F's zone is classified as before.
///
/// # Errors
/// Those of the classification (a face without surface is refused there); `SM_ERR_NULL_POINTER`
/// for a corner without cap or rib edge, a solver without the other side's surface or a face
/// without surface, and those of the corner's lookups (the rail end at neither of its
/// geometry's rails); an unported or cancelled solve. A failure of the solve's own
/// evaluations and drops keeps the rail end unknown.
fn classify_rail_end(
    k: &Kernel,
    target: &mut Brep,
    pseudo: &FilletBrep,
    corner: &FilletCorner,
    solvers: &dyn SweptSolvers,
    face: FaceId,
    rail_end: VertexId,
) -> Result<PointClassification<EntityRef>> {
    let point = pseudo.vertex_point(rail_end)?;
    let zone = zone_tol3d(k, target.face(face)?.tolerance);
    let mut on = PointClassification::new(zone);
    point_3d_classify(
        k,
        target,
        face,
        point,
        zone,
        true,
        &mut on,
        Point3dClassifyOptions::default(),
    )?;
    if on.point_class() != PointClassType::Unknown {
        return Ok(on);
    }
    // the corner's data the solve reads. A missing piece is the caller's corner input, and
    // its error propagates as `calc_end_cap_edges`' does; a corner without a constant-radius
    // solver has nothing to solve with
    let cap = corner
        .end_cap
        .as_ref()
        .ok_or_else(|| bad_input(OP, CornerInput::EventNotSet, None))?;
    let SurfaceKind::Plane(plane) = cap.kind() else {
        return Ok(on);
    };
    let rib = first_edge(corner)?;
    let geom = match eu1::primary_edgeuse(pseudo.brep(), rib)? {
        Some(eu) => pseudo.fillet_edgeuse(eu)?.fillet_geom(),
        None => None,
    };
    let Some(geom) = geom else {
        return Ok(on);
    };
    let Some(solver) = pseudo.geom(geom)?.fillet_solver() else {
        return Ok(on);
    };
    // the offsets are the solver's radii times its orientations, its fixed data: the offset
    // surfaces' own distances are working state its solves overwrite. A solver whose
    // offsets change along the blend (constant distance, variable radius) is not solved
    let Some(offsets) = solvers.constant_offsets(solver)? else {
        return Ok(on);
    };
    // the rail end's rail is the solver's side on F; the other side is G
    let side = pseudo.rail_index_of_vertex(geom, Some(rail_end))?;
    let other = usize::from(side == 0);
    // the rail index is 0 or 1
    let [o0, o1] = offsets;
    let (f_distance, g_offset) = if side == 0 { (o0, o1) } else { (o1, o0) };
    let f_distance = f_distance.abs();
    let fs = solvers.solver(solver)?;
    let g = solver_surface(fs, other)?.surface.base_surface();
    // F is solved on the face's own surface (after a rollover the rail lies on the face
    // rolled onto, which need not be one of the solver's faces), offset by the solver's
    // distance on its side, towards the centre that lies the solver's signed offset from G
    let f = crate::topology::face::p2::surface(target, face)?
        .ok_or_else(|| face_without_surface(OP, face))?
        .clone_for_evaluation()?;
    // the solve's own evaluations and drops: one that fails proves nothing about the
    // point, so the rail end keeps its class (unknown, the conservative side)
    let solved = || -> Result<Option<Point3>> {
        let f_domain = f.natural_uv_domain_with_nurb(k)?;
        let g_domain = g.natural_uv_domain_with_nurb(k)?;
        let foot = f.drop_point::<NoObject>(k, point, &f_domain, &DropPointOptions::default())?;
        if !foot.success {
            return Ok(None);
        }
        let at = f.evaluate_point(k, foot.result_uv)?;
        let n = f.evaluate_normal(k, foot.result_uv, Side::Left, Side::Left)?;
        let mut sign = None;
        let mut best = BIG_DOUBLE;
        for s in [1.0, -1.0] {
            let centre = at + n * (s * f_distance);
            let on_g =
                g.drop_point::<NoObject>(k, centre, &g_domain, &DropPointOptions::default())?;
            if !on_g.success {
                continue;
            }
            let q = g.evaluate_point(k, on_g.result_uv)?;
            let n_g = g.evaluate_normal(k, on_g.result_uv, Side::Left, Side::Left)?;
            let miss = ((centre - q).dot(n_g) - g_offset).abs();
            if miss < best {
                best = miss;
                sign = Some(s);
            }
        }
        let Some(sign) = sign else {
            return Ok(None);
        };
        rail_end_on_surfaces(
            k,
            &f,
            sign * f_distance,
            g,
            g_offset,
            plane.is_planar().0,
            plane.evaluate_normal(),
            point,
            zone,
        )
    };
    let at = match solved() {
        Ok(Some(at)) => at,
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Ok(None) | Err(_) => return Ok(on),
    };
    let mut on_solved = PointClassification::new(zone);
    point_3d_classify(
        k,
        target,
        face,
        at,
        zone,
        true,
        &mut on_solved,
        Point3dClassifyOptions::default(),
    )?;
    Ok(on_solved)
}

/// The fork's `SmBlendCorner::CalcEndCapEdges` (41a39ec): an End at a smooth vertex's
/// cap edges on the side faces, each the face's intersection with the cap's plane
/// between the rail's end and the vertex. A rail ending off its side face (rolling over
/// the face's tangent edge into the End) is refused, no radius building it.
///
/// # Errors
/// `SM_ERR_NULL_POINTER` without cap, edge, face, vertex, solver or curve; `SM_ERR` for an
/// unprocessed vertex; those of the classification, of the cap edge's heading
/// ([`cap_edge_heading`]) and of the intersection, among them
/// [`BlendFailure::SrfSrfHeadingNotFollowed`] where no curve leaves the vertex on the
/// heading's side.
fn calc_end_cap_edges(
    k: &Kernel,
    target: &mut Brep,
    pseudo: &mut FilletBrep,
    corner: &FilletCorner,
    solvers: &dyn SweptSolvers,
) -> Result<Option<EndRefusal>> {
    let cap = corner
        .end_cap
        .as_ref()
        .ok_or_else(|| bad_input(OP, CornerInput::EventNotSet, None))?;
    for &fe in corner.edges.iter().skip(1) {
        if pseudo.fillet_edge(fe)?.fillet_edge_type() != FilletEdgeType::Precomputed
            || edge::curve(pseudo.brep(), fe)?.is_some()
        {
            continue;
        }
        let face = original_face(pseudo, fe)?;
        let (start, end) = edge_ends(pseudo, fe)?;
        if !pseudo.fillet_vertex(start)?.is_processed()
            || !pseudo.fillet_vertex(end)?.is_processed()
        {
            return Err(bad_input(
                OP,
                CornerInput::VertexNotProcessed,
                Some(EntityRef::Edge(fe)),
            ));
        }
        // The rail's end must lie on the side face (a side face ending tangentially at the
        // vertex, as a round at its contact line, can have the rail roll over onto the face
        // beyond).
        let rail_end =
            if pseudo.fillet_vertex(start)?.fillet_vertex_type() == FilletVertexType::OnVertex {
                end
            } else {
                start
            };
        let on = classify_rail_end(k, target, pseudo, corner, solvers, face, rail_end)?;
        if on.point_class() == PointClassType::Unknown {
            // The rail ends off its side face, past the face's tangent edge at the vertex:
            // it rolls over into the End, which is not built. That edge runs through the
            // vertex, on the cap's plane, so the ball touching the side face on it at the
            // plane is the vertex itself: no radius keeps the rail on its face up to the
            // plane.
            let rib = first_edge(corner)?;
            let fs = solvers.solver(rib_solver(pseudo, rib)?)?;
            let blended = solver_edgeuse(fs, 0)?;
            return Ok(Some(EndRefusal {
                comment: ROLLS_INTO_SMOOTH_END.to_string(),
                fit: 0.0,
                edge: eu1::edge(target, blended)?,
                reason: None,
                narrow_end_face: None,
            }));
        }
        // Not the fork's (#2406): the rail's end on the side face's own edge at the
        // vertex, that edge lying on the cap's plane up to the vertex (the ball touching
        // the face on its boundary there): the cap's edge on the face is that edge's piece
        // (`SM_FE_ON_EDGE`, as an End's edges along its side edges), not a second curve
        // laid on it.
        if let Some(side) = side_edge_in_cap(
            k,
            target,
            corner,
            face,
            &on,
            pseudo.vertex_point(rail_end)?,
            cap,
        )? {
            let cap_edge = pseudo.fillet_edge_mut(fe)?;
            cap_edge.set_fillet_edge_type(FilletEdgeType::OnEdge);
            cap_edge.set_original_edge(Some(side));
            continue;
        }
        let start_pt = pseudo.vertex_point(start)?;
        let end_pt = pseudo.vertex_point(end)?;
        let surface = crate::topology::face::p2::surface(target, face)?
            .ok_or_else(|| face_without_surface(OP, face))?
            .clone_for_evaluation()?;
        // Not the fork's (tangency-labs/solidcraft#21941): the cap's edge is the curve that
        // leaves the vertex into the side face ([`cap_edge_heading`]), not the chord's span,
        // which on a closed curve runs the long way round from a vertex at its closure.
        let vertex_at_start = rail_end == end;
        let heading = cap_edge_heading(k, target, pseudo, corner, solvers, face, cap)?;
        let curve = if let Some(mut heading) = heading {
            let (from, to) = if vertex_at_start {
                (start_pt, end_pt)
            } else {
                (end_pt, start_pt)
            };
            let mut curve = srf_srf_intersection(
                k,
                Some(from),
                Some(to),
                Some(&mut heading),
                None,
                &surface,
                cap,
                corner.approx_tol_3d,
                corner.tangency_tol_radians,
                SrfSrfOptions {
                    closed_by_start_direction: true,
                    heading_side_only: true,
                    ..SrfSrfOptions::default()
                },
            )?
            .curve_3d;
            if !vertex_at_start {
                if let Some(c) = curve.as_mut() {
                    let span = c.natural_interval();
                    let _ = c.reverse_parameterization(k, &span)?;
                }
            }
            curve
        } else {
            let mut dir = end_pt - start_pt;
            srf_srf_intersection(
                k,
                Some(start_pt),
                Some(end_pt),
                Some(&mut dir),
                None,
                &surface,
                cap,
                corner.approx_tol_3d,
                corner.tangency_tol_radians,
                SrfSrfOptions::default(),
            )?
            .curve_3d
        };
        let curve = curve.ok_or_else(|| {
            unbuildable_with(OP, CornerStep::EndSideFaceMissesCap, SM_ERR_NULL_POINTER)
        })?;
        set_edge_curve(pseudo.brep_mut(), fe, Some(curve))?;
    }
    Ok(None)
}

/// Not the fork's (tangency-labs/solidcraft#21941): the direction an End's cap edge on the side
/// face `face` (F) leaves the corner's vertex, where F meets the cap's plane: square to F's
/// normal and to the plane's there, turned into F (along the blended edge use's binormal on
/// F, which points into the face). The cap's edge on F is the curve from the vertex to the
/// rail's end that leaves this way: where F meets the plane in a closed curve (a sphere's
/// equator), the span between the parameters the two points drop to runs the long way round
/// from a vertex at the curve's closure (on the sphere's seam), out of F, and left the strip
/// the round takes off F open ("the trim leaks"). `None` where the direction is not defined: a
/// cap that is not a plane, a blended edge with no use on F, or F tangent to the plane at the
/// vertex; the chord is used there, as the fork does.
///
/// # Errors
/// Those of the corner's vertex, rib, solver and blended edge use lookups (no vertex given, a
/// solver missing its edge use); those of the topology queries and of the binormal at the
/// vertex.
fn cap_edge_heading(
    k: &Kernel,
    target: &mut Brep,
    pseudo: &FilletBrep,
    corner: &FilletCorner,
    solvers: &dyn SweptSolvers,
    face: FaceId,
    cap: &crate::surface::surface::Surface,
) -> Result<Option<Vec3>> {
    use crate::topology::edgeuse::p3::{evaluate_binormal, BinormalOptions};
    let SurfaceKind::Plane(plane) = cap.kind() else {
        return Ok(None);
    };
    let vertex = corner_vertex(corner)?;
    let rib = first_edge(corner)?;
    let fs = solvers.solver(rib_solver(pseudo, rib)?)?;
    let fil_eu = solver_edgeuse(fs, 0)?;
    let eu = if face_of(target, fil_eu)? == face {
        fil_eu
    } else {
        match eu1::radial(target, fil_eu)? {
            Some(radial) if face_of(target, radial)? == face => radial,
            _ => return Ok(None),
        }
    };
    let blended = edge_of(target, eu)?;
    let ivl = edge::interval(target, blended)?;
    let at = if edge::start_vertex(target, blended)? == Some(vertex) {
        ivl.min()
    } else {
        ivl.max()
    };
    let into = evaluate_binormal(k, target, eu, at, true, &BinormalOptions::default())?;
    let along = into.face_normal.cross(plane.evaluate_normal());
    let Ok(along) = along.unitize() else {
        return Ok(None);
    };
    Ok(Some(if along.dot(into.binormal) < 0.0 {
        -along
    } else {
        along
    }))
}

/// Whether the blended edge's face `face` (F) ends at `vertex` in an edge T tangent to
/// the face beyond it: F's one edge at the vertex other than the blended edge (of
/// `fil_eu`), tested as the rail's rollover tests its side edges
/// (`sm_TestManifoldTangentRollover` within the solver's `tangency_tol_rad`).
///
/// # Errors
/// Those of the topology queries and the tangency test.
fn ends_in_tangent_edge(
    k: &Kernel,
    target: &mut Brep,
    fil_eu: EdgeuseId,
    face: FaceId,
    vertex: VertexId,
    tangency_tol_rad: f64,
) -> Result<bool> {
    let fil_edge = edge_of(target, fil_eu)?;
    if face_of(target, fil_eu)? != face && radial_face(target, fil_eu)? != face {
        return Ok(false);
    }
    let mut others = vertex::edges(target, vertex, Some(face))?
        .into_iter()
        .filter(|&e| e != fil_edge);
    let (Some(side), None) = (others.next(), others.next()) else {
        return Ok(false);
    };
    Ok(
        crate::blend::fillet_solver::p1::test_manifold_tangent_rollover(
            k,
            target,
            side,
            tangency_tol_rad,
        )?
        .0,
    )
}

/// Not the fork's (#2406): whether an End at a smooth
/// vertex waits for its rails' rollover. A rail that ends on the cap's plane off its side
/// face F, F being a face of the blended edge whose edge T at the vertex is tangent to the
/// face G beyond, has left F across T: the ball rolls over T onto G before the plane. The
/// rails' rollover (`TestRollOver`, run after the corners' edges) splits the blend where
/// the rail crosses T, traces the rest on G, ends both rails on the plane again and puts
/// the cap's edge there on G: the End's edges are built then, in the adjusted corner's
/// pass, and not now (on F's surface, which does not run on past T). Only while the rails
/// are still to be rolled over (`rolls_over`: the executive classifies them, not in a cliff
/// overflow); a rail ending off a face of any other kind is refused as the fork refuses it
/// ([`ROLLS_INTO_SMOOTH_END`]).
///
/// # Errors
/// `SM_ERR_NULL_POINTER` without cap, edge, face, vertex, solver or blended edge use;
/// those of the classification and the tangency test.
pub fn end_awaits_rollover(
    k: &Kernel,
    target: &mut Brep,
    pseudo: &FilletBrep,
    corner: &FilletCorner,
    solvers: &dyn SweptSolvers,
    rolls_over: bool,
) -> Result<bool> {
    end_rolls_over(k, target, pseudo, corner, solvers, rolls_over, true)
}

/// Not the fork's (#2406): whether an End at a smooth vertex
/// can wait for its rails' rollover, before its rail ends are found
/// ([`end_awaits_rollover`] without its rail end off the side face): F, a face of the
/// blended edge that a cap edge lies on, has its other edge at the vertex tangent to the
/// face beyond. Then a rail that does not reach the End's plane on F's surface run on
/// past that edge is given its traced end for now ([`place_rolled_rail_end`]): the rails'
/// rollover traces it again on the face beyond, up to the plane.
///
/// # Errors
/// As [`end_awaits_rollover`].
pub fn end_can_await_rollover(
    k: &Kernel,
    target: &mut Brep,
    pseudo: &FilletBrep,
    corner: &FilletCorner,
    solvers: &dyn SweptSolvers,
    rolls_over: bool,
) -> Result<bool> {
    end_rolls_over(k, target, pseudo, corner, solvers, rolls_over, false)
}

/// Not the fork's (#2406): whether an End at a smooth vertex
/// has a cap edge on a face F of the blended edge (of `fil_eu`) whose other edge at the
/// vertex is tangent to the face beyond (`sm_TestManifoldTangentRollover` within
/// `tangency_tol_rad`): the ball can roll over that edge before the End's plane
/// ([`end_can_await_rollover`] as the trace sees it, before the rails' classification).
///
/// # Errors
/// `SM_ERR_NULL_POINTER` without the corner's vertex or a cap edge's face; those of the
/// topology queries and the tangency test.
pub fn end_past_tangent_edge(
    k: &Kernel,
    target: &mut Brep,
    pseudo: &FilletBrep,
    corner: &FilletCorner,
    fil_eu: EdgeuseId,
    tangency_tol_rad: f64,
) -> Result<bool> {
    if corner.blend.map(|b| b.end).unwrap_or_default() != super::BlendEnd::AtSmooth {
        return Ok(false);
    }
    let vertex = corner_vertex(corner)?;
    for &fe in corner.edges.iter().skip(1) {
        if pseudo.fillet_edge(fe)?.fillet_edge_type() != FilletEdgeType::Precomputed
            || edge::curve(pseudo.brep(), fe)?.is_some()
        {
            continue;
        }
        let face = original_face(pseudo, fe)?;
        if ends_in_tangent_edge(k, target, fil_eu, face, vertex, tangency_tol_rad)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Not the fork's (#2406): an End's rail end `fv` that its rail does not reach on the
/// End's plane, at an End that can wait for the rollover ([`end_can_await_rollover`]):
/// the rail's traced end nearer the corner's vertex, for now. The rails' rollover traces
/// the rail again on the face beyond and finds the rail end on the plane then
/// (`Recovery::end_vertex`). False, and nothing set, for a vertex that is not an End's rail
/// end left by a failed crossing (`SM_FIL_SURF_INT_FAILURE`) or whose rail is not traced.
///
/// # Errors
/// `SM_ERR_NULL_POINTER` without the corner's vertex; those of the topology queries and
/// evaluations.
pub fn place_rolled_rail_end(
    k: &Kernel,
    target: &Brep,
    pseudo: &mut FilletBrep,
    corner: &FilletCorner,
    fv: VertexId,
) -> Result<bool> {
    let record = pseudo.fillet_vertex(fv)?;
    if record.fillet_vertex_type() != FilletVertexType::RailXExtendedEdgeuse
        || record.status() != FilStatus::SurfIntFailure
    {
        return Ok(false);
    }
    place_at_traced_end(k, target, pseudo, corner, fv)
}

/// Not the fork's: gives rail end `fv` its rail's traced end nearer the corner's vertex, for
/// now: the point the rails' rollover starts from, which skips a rail's last piece where its
/// end has none ([`place_rolled_rail_end`]; an End that waits as [`EndEdges::AwaitsRollover`],
/// tangency-labs/solidcraft#38477). False, and nothing set, where its rail is not traced.
///
/// # Errors
/// `SM_ERR_NULL_POINTER` without the corner's vertex; those of the topology queries and
/// evaluations.
pub fn place_at_traced_end(
    k: &Kernel,
    target: &Brep,
    pseudo: &mut FilletBrep,
    corner: &FilletCorner,
    fv: VertexId,
) -> Result<bool> {
    let mut rail = None;
    for e in vertex::edges(pseudo.brep(), fv, None)? {
        if pseudo.fillet_edge(e)?.fillet_edge_type() == FilletEdgeType::Rail {
            rail = Some(e);
            break;
        }
    }
    let Some(rail) = rail else {
        return Ok(false);
    };
    let Some(curve) = edge::curve(pseudo.brep(), rail)?.cloned() else {
        return Ok(false);
    };
    let at = vertex::point(target, corner_vertex(corner)?)?;
    let interval = curve.natural_interval();
    let first = curve.evaluate_point(k, interval.min())?;
    let last = curve.evaluate_point(k, interval.max())?;
    let end = if first.distance(at) <= last.distance(at) {
        first
    } else {
        last
    };
    crate::blend::fillet_geom::p4::set_vertex_point(pseudo.brep_mut(), fv, end)?;
    pseudo
        .fillet_vertex_mut(fv)?
        .set_status(FilStatus::Processed);
    Ok(true)
}

fn end_rolls_over(
    k: &Kernel,
    target: &mut Brep,
    pseudo: &FilletBrep,
    corner: &FilletCorner,
    solvers: &dyn SweptSolvers,
    rolls_over: bool,
    rail_end_off_face: bool,
) -> Result<bool> {
    if !rolls_over || corner.blend.map(|b| b.end).unwrap_or_default() != super::BlendEnd::AtSmooth {
        return Ok(false);
    }
    let vertex = corner_vertex(corner)?;
    for &fe in corner.edges.iter().skip(1) {
        if pseudo.fillet_edge(fe)?.fillet_edge_type() != FilletEdgeType::Precomputed
            || edge::curve(pseudo.brep(), fe)?.is_some()
        {
            continue;
        }
        let face = original_face(pseudo, fe)?;
        let (start, end) = edge_ends(pseudo, fe)?;
        let rail_end =
            if pseudo.fillet_vertex(start)?.fillet_vertex_type() == FilletVertexType::OnVertex {
                end
            } else {
                start
            };
        if rail_end_off_face {
            if !pseudo.fillet_vertex(rail_end)?.is_processed() {
                continue;
            }
            let on = classify_rail_end(k, target, pseudo, corner, solvers, face, rail_end)?;
            if on.point_class() != PointClassType::Unknown {
                continue;
            }
        }
        let rib = first_edge(corner)?;
        let fs = solvers.solver(rib_solver(pseudo, rib)?)?;
        let fil_eu = solver_edgeuse(fs, 0)?;
        if ends_in_tangent_edge(k, target, fil_eu, face, vertex, fs.tangency_tolerance)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Not the fork's (tangency-labs/solidcore#2864): an End at a smooth vertex whose blended edge
/// runs on there across a seam's vertex into the rest of its own curve, between the same two
/// faces ([`side_edgeuse_across_seam_vertex`]'s narrow rule, the side edge's in 63c7962). A
/// seam is the surface's parameterisation, not a feature: the round runs on there or not at
/// all, and never ends in a step. A blend of constant size runs on across it (its edge's
/// continuation is blended with it, `FilletParametersAccess::parameters_runs_on_across_seams`),
/// so this End is met only by a variable round, whose law runs along its own edge and gives
/// no radius past it: refused, no radius building it.
///
/// # Errors
/// `SM_ERR_NULL_POINTER` without the corner's blended edge use or vertex; those of the seam
/// and G1 tests.
fn runs_on_across_seam(
    k: &Kernel,
    target: &mut Brep,
    corner: &FilletCorner,
) -> Result<Option<EndRefusal>> {
    let fil_eu = corner
        .solver_eus
        .as_ref()
        .and_then(|eus| eus.first().copied())
        .ok_or_else(|| filleted_eus_not_given(corner))?;
    let vertex = corner_vertex(corner)?;
    let tol_deg = rad_to_deg(corner.tangency_tol_radians);
    if side_edgeuse_across_seam_vertex(k, target, fil_eu, vertex, tol_deg)?.is_none() {
        return Ok(None);
    }
    Ok(Some(EndRefusal {
        comment: RUNS_ON_ACROSS_SEAM.to_string(),
        fit: 0.0,
        edge: eu1::edge(target, fil_eu)?,
        reason: None,
        narrow_end_face: None,
    }))
}

/// Whether the rail end `record` lies on an edge use of one of `concave_rims` (not the fork's,
/// #24779; [`calc_end_edge_geom`]).
///
/// # Errors
/// Those of the edge use's edge.
fn on_concave_rim(
    target: &Brep,
    record: &crate::blend::fillet_geom::p1::FilletVertex,
    concave_rims: &[EdgeId],
) -> Result<bool> {
    if concave_rims.is_empty() || record.point_class() != PointClassType::Edgeuse {
        return Ok(false);
    }
    let Some(EntityRef::Edgeuse(on)) = record.point_class_object() else {
        return Ok(false);
    };
    Ok(concave_rims.contains(&edge_of(target, on)?))
}

/// The fork's `SmBlendCorner::CalcEndEdgeGeom` (41a39ec) before its closing
/// `SmFilletCorner::CalcCornerEdgeGeom`, which the caller runs: an End at a smooth vertex
/// computes its cap's edges ([`calc_end_cap_edges`]), unless its edge runs on there across a
/// seam's vertex (refused, `runs_on_across_seam`; not the fork's); an End's end rib (or, on more than
/// one end face, its two rail ends) whose rail misses its side edge — its end found on the
/// side edge's line past the edge's end, or, in a cliff overflow (`cliff_overflow`), off
/// the fillet — is, in a cliff overflow, left open (`note_open_end`, the end rib deleted),
/// else refused naming the radius at which the rail reaches the side edge's far end
/// ([`EndRefusal`]). Not the fork's (solidcore#3497): in a cliff overflow, an End on more than
/// one end face runs on past them, its rails not trimmed. Not the fork's (#24779): a concave round's End of mixed convexity whose
/// side edge is one of `concave_rims`, the rims of a cliff overflow's concave overflow trim
/// (whose walls continued trim the blend over them), is left open the same way, whether its
/// rail passes over that edge or touches it, not refused.
///
/// # Errors
/// `SM_ERR_NULL_POINTER` for missing vertices, edge uses, faces, surfaces or curves;
/// `SM_ERR` for an open end whose end face is a face of the blended edge, or a refusal
/// whose rail does not run past its side edge; those of the drops, the coincidence test,
/// the deletion and the cap's edges.
#[allow(clippy::too_many_lines)] // one fork routine
pub fn calc_end_edge_geom(
    k: &mut Kernel,
    target: &mut Brep,
    pseudo: &mut FilletBrep,
    corner: &mut FilletCorner,
    solvers: &dyn SweptSolvers,
    cliff_overflow: bool,
    concave_rims: &[EdgeId],
    note_open_end: &mut dyn FnMut(EdgeuseId, VertexId, FaceId, bool) -> Result<()>,
) -> Result<EndEdges> {
    let end = corner.blend.map(|b| b.end).unwrap_or_default();
    if end == super::BlendEnd::AtSmooth {
        // a round never ends at a seam's vertex (#2864): where the edge it runs on into is
        // its own curve continued across one, the End is refused
        if let Some(refusal) = runs_on_across_seam(k, target, corner)? {
            return Ok(EndEdges::Refused(refusal));
        }
    }
    if end == super::BlendEnd::Met {
        // (asked again, in the adjusted corners' pass) its ribs are its edges
        return Ok(EndEdges::Built);
    }
    if end == super::BlendEnd::AtSmooth || end == super::BlendEnd::Capped {
        // the cap's edges on the side faces (they need only the vertices), then the end rib
        // (a capped End asked again, in the adjusted corners' pass, has them already)
        return Ok(EndEdges::of(calc_end_cap_edges(
            k, target, pseudo, corner, solvers,
        )?));
    }
    // A concave round's End of mixed convexity (its end rib, then the cap's two edges): a
    // rail that misses the side edge of the other convexity passes over it, and the round
    // would run on past the end face, adding material over it: refused, naming the largest
    // radius whose rail still ends on that edge (54a4ee7, RefuseEndOverflowingSideEdge).
    // Not the fork's (#24779): where that side edge is a rim of the concave overflow trim
    // (`concave_rims`: the rail runs off its face across it into the void, or touches it), the
    // end face continued cuts the blend there and the trim at creases keeps what lies inside
    // the body: left open below as a convex blend's mixed rib is.
    let mut concave_passes_over = false;
    let first_is_side = match corner.edges.first() {
        Some(&e) => pseudo.fillet_edge(e)?.fillet_edge_type() == FilletEdgeType::FilletXSideFace,
        None => false,
    };
    if end == super::BlendEnd::OnEndFace
        && corner.edges.len() == 3
        && corner.foot_ribs.is_empty()
        && first_is_side
        && corner.vertices.len() >= 2
    {
        let fil_eu = corner
            .solver_eus
            .as_ref()
            .and_then(|eus| eus.first().copied())
            .ok_or_else(|| filleted_eus_not_given(corner))?;
        let fil_edge = edge_of(target, fil_eu)?;
        let concave = is_concave_edge(k, target, fil_edge)?;
        let vertex = corner_vertex(corner)?;
        for kk in 0..2 {
            if !concave {
                break;
            }
            let Some(&fv) = corner.vertices.get(kk) else {
                continue;
            };
            let record = pseudo.fillet_vertex(fv)?;
            if on_concave_rim(target, record, concave_rims)? {
                concave_passes_over = true;
                break;
            }
            if record.status() != FilStatus::NoIntRailEu
                || record.point_class() != PointClassType::Edgeuse
            {
                continue;
            }
            let Some(EntityRef::Edgeuse(looked_on)) = record.point_class_object() else {
                return Err(not_on_side_edge_use(fv));
            };
            // the side edge from the vertex, continued across seams' vertices up to where
            // the rail's end was last looked for (CalcRailIntEdgeuse; 63c7962)
            let chain = side_edge_chain_to(k, target, corner, looked_on)?;
            let side_eu = *chain.first().ok_or_else(|| {
                missing_defect(
                    OP,
                    "the side edge's chain, which holds at least the edge use it is walked back from, is empty",
                )
            })?;
            if same_convexity_edges(k, target, fil_eu, side_eu, vertex)? {
                continue;
            }
            // Not the fork's (#24374): a rail rolled onto a sharp edge R of its face (#24403's
            // edge contact) does not pass over its side edge: it runs on R to R's end P, the
            // side edge's far end, and misses the side edge there by its fit only
            // (`end_rail_on_rolled_edge_end`), where it is ended. The refusal below would
            // judge it with F's offset surface, R's pipe, and name the round's own radius less
            // the part's tolerance (2.99999 for a 3 round, 7.99999 for an 8).
            if end_rail_on_rolled_edge_end(
                k, target, pseudo, corner, solvers, fil_eu, fv, looked_on,
            )? {
                continue;
            }
            let side_faces = [face_of(target, side_eu)?, radial_face(target, side_eu)?];
            let mut other_face = face_of(target, fil_eu)?;
            if side_faces.contains(&other_face) {
                other_face = radial_face(target, fil_eu)?;
            }
            return refuse_end_overflowing_side_edge(
                k, target, solvers, fil_eu, &chain, other_face,
            )
            .map(EndEdges::Refused);
        }
    }
    // Not the fork's (SolidCraft #27668): a convex blend's End of mixed convexity (its rib
    // across the end face continued and the cap's two edges), in a cliff overflow, where a
    // rail ran off its face into the body's material before its side edge ended it: left
    // open below as a single-rib End is, its cap with it; so is a concave one whose rail
    // passes over its side edge (#24779, above)
    let mixed_rib = match corner.edges.first().copied() {
        Some(rib)
            if cliff_overflow
                && end == super::BlendEnd::OnEndFace
                && corner.edges.len() == 3
                && corner.foot_ribs.is_empty()
                && first_is_side
                && (concave_passes_over
                    || mixed_end_rail_in_material(k, target, pseudo, corner, rib)?) =>
        {
            Some(rib)
        }
        _ => None,
    };
    // Not the fork's (T-6526): a round's End of mixed convexity whose rail on F missed a side
    // edge along which F runs on tangentially into the end face (a rim round running into its
    // end face: the edge its circle of contact). The rail meets such an edge only where the
    // ball touching F on it also touches the other face G; past the largest such ball no
    // round of the size reaches the edge, and the End is refused, naming that ball's radius.
    if mixed_rib.is_none() && !cliff_overflow {
        if let Some(refusal) =
            refuse_mixed_end_past_smooth_side_edge(k, target, pseudo, corner, solvers, end)?
        {
            return Ok(EndEdges::Refused(refusal));
        }
    }
    let end_rib = if corner.edges.len() == 1 {
        corner.edges.first().copied()
    } else {
        mixed_rib
    };
    // An end on more than one end face (MakeEndOnEndFace: a corner of more than three
    // edges of one convexity) has its two rail ends and no end rib: the global merge cuts
    // the fillet off where it meets those faces, which holds only where both rails reach
    // their side edges.
    let on_end_faces =
        end == super::BlendEnd::OnEndFace && corner.edges.is_empty() && corner.vertices.len() == 2;
    let rib_is_side = match end_rib {
        Some(rib) => pseudo.fillet_edge(rib)?.fillet_edge_type() == FilletEdgeType::FilletXSideFace,
        None => false,
    };
    // on end faces, the two rail ends; else the end rib's ends, a side edge's rib
    let (start_fv, end_fv) = match (on_end_faces, corner.vertices.as_slice(), end_rib) {
        (true, &[start, end], _) => (start, end),
        (false, _, Some(rib)) if rib_is_side => edge_ends(pseudo, rib)?,
        _ => return Ok(EndEdges::Built),
    };
    // Not the fork's (tangency-labs/solidcore#3497): in a cliff overflow the trim at creases
    // cuts the fillet off instead, where it meets each end face as where it meets any face past
    // a cliff, so the fillet runs on past them: neither rail is trimmed at its side edge.
    if on_end_faces && cliff_overflow {
        for fv in [start_fv, end_fv] {
            pseudo
                .fillet_vertex_mut(fv)?
                .set_status(FilStatus::NoIntRailEu);
        }
        return Ok(EndEdges::Built);
    }
    // on end faces there is no end rib, which the open end and the merge delete
    let rib_of = |end_rib: Option<EdgeId>| {
        end_rib.ok_or_else(|| {
            bad_input_with(OP, CornerInput::TopologyMismatch, None, SM_ERR_NULL_POINTER)
        })
    };
    let missed = |miss: VertexId, other: VertexId| -> Result<bool> {
        Ok(
            pseudo.fillet_vertex(miss)?.status() == FilStatus::NoIntRailEu
                && pseudo.fillet_vertex(other)?.is_processed(),
        )
    };
    let mut miss_fv = if missed(start_fv, end_fv)? {
        Some(start_fv)
    } else if missed(end_fv, start_fv)? {
        Some(end_fv)
    } else {
        None
    };
    let mut misses = [
        pseudo.fillet_vertex(start_fv)?.status() == FilStatus::NoIntRailEu,
        pseudo.fillet_vertex(end_fv)?.status() == FilStatus::NoIntRailEu,
    ];
    // A rail's end found on the side edge's line continued past the edge's end
    // (SmFilletSolver::RailEdgeuseIntersect continues a straight side edge) misses the side
    // edge itself, however close past the end. In a cliff overflow a rail can also miss its
    // side edge with the intersection clamped to the side edge's far vertex, off the
    // fillet; and both rails can miss there.
    let fillet_surface = if cliff_overflow {
        let rib = rib_of(end_rib)?;
        let rib_eu = eu1::primary_edgeuse(pseudo.brep(), rib)?.ok_or_else(|| {
            bad_setup(OP, FilletSetUp::PrimaryEdgeUse, Some(EntityRef::Edge(rib)))
        })?;
        let rib_geom = pseudo
            .fillet_edgeuse(rib_eu)?
            .fillet_geom()
            .ok_or_else(|| {
                bad_input(
                    OP,
                    CornerInput::EdgeUseWithoutFilletGeometry,
                    Some(EntityRef::Edgeuse(rib_eu)),
                )
            })?;
        Some(
            pseudo
                .geom(rib_geom)?
                .fillet_surface(None)?
                .cloned()
                .ok_or_else(|| {
                    solver_input(
                        OP,
                        SolverFailure::FilletGeomWithoutSurface {
                            fillet_geom: rib_geom,
                        },
                        None,
                    )
                })?,
        )
    } else {
        None
    };
    for (miss, fv) in misses.iter_mut().zip([start_fv, end_fv]) {
        if *miss || !pseudo.fillet_vertex(fv)?.is_processed() {
            continue;
        }
        let point = pseudo.vertex_point(fv)?;
        let mut off = false;
        if let Some(surface) = fillet_surface.as_ref() {
            let dropped = surface.drop_point::<NoObject>(
                k,
                point,
                &surface.natural_uv_domain_with_nurb(k)?,
                &DropPointOptions::default(),
            )?;
            off = !dropped.success || dropped.gap > 10.0 * corner.approx_tol_3d;
        }
        let record = pseudo.fillet_vertex(fv)?;
        if !off && record.point_class() == PointClassType::Edgeuse {
            let Some(EntityRef::Edgeuse(side_eu)) = record.point_class_object() else {
                return Err(not_on_side_edge_use(fv));
            };
            let side_edge = edge_of(target, side_eu)?;
            let curve = curve_of(target, side_edge)?;
            let on_side = curve.drop_point(
                k,
                &edge::interval(target, side_edge)?,
                point,
                None,
                BIG_DOUBLE,
                None,
                SolverOperation::Minimize,
            )?;
            off = !on_side.success || on_side.distance > corner.approx_tol_3d;
        }
        // (#24779) a rail end on a rim of the concave overflow trim (a touch where the rail
        // is nowhere on its face): the wall continued trims the blend there instead
        if !off && concave_passes_over && on_concave_rim(target, record, concave_rims)? {
            off = true;
        }
        if off {
            *miss = true;
            if cliff_overflow {
                // its rail is not trimmed there
                pseudo
                    .fillet_vertex_mut(fv)?
                    .set_status(FilStatus::NoIntRailEu);
            }
        }
    }
    if (cliff_overflow || miss_fv.is_none()) && (misses[0] || misses[1]) {
        miss_fv = Some(if misses[0] { start_fv } else { end_fv });
    }
    let both_miss = cliff_overflow && misses[0] && misses[1];
    // Not the fork's (#23834): a rail whose end lies on the edge beyond its side edge, across
    // the side edge's far end where the end face G runs on tangentially into a face H
    // ([`side_edgeuse_across_end_face_run_on`]), ends where the round meets G and H, which
    // are one smooth surface there: no single end face holds the End's rib. The end rib is
    // deleted and the global merge cuts the round on G and H, as where the end face runs on
    // past a side edge the rail runs past (below). Only where the rail's search took that
    // step (`FilletVertex::end_face_run_on`): a rail end reached on such an edge another way
    // (a half-arc rim's halves across their seam) keeps its End.
    if !cliff_overflow && miss_fv.is_none() && end_rib.is_some() {
        for fv in [start_fv, end_fv] {
            let record = pseudo.fillet_vertex(fv)?;
            let on = match record.point_class_object() {
                Some(EntityRef::Edgeuse(on)) => Some(on),
                _ => None,
            };
            if record.point_class() == PointClassType::Edgeuse
                && on.is_some()
                && record.end_face_run_on() == on
            {
                let rib = rib_of(end_rib)?;
                pseudo.delete_wire_fillet_edge(k, rib)?;
                corner.edges.clear();
                return Ok(EndEdges::GlobalMerge);
            }
        }
    }
    let Some(miss_fv) = miss_fv else {
        return Ok(EndEdges::Built);
    };
    let other_end = other_rail_end(miss_fv, start_fv, end_fv, misses);
    let record = pseudo.fillet_vertex(miss_fv)?;
    if record.point_class() != PointClassType::Edgeuse {
        return Ok(EndEdges::Built);
    }
    // The side edge the rail missed, and the fillet's side face it does not bound.
    let Some(EntityRef::Edgeuse(looked_on)) = record.point_class_object() else {
        return Err(not_on_side_edge_use(miss_fv));
    };
    let side_eu = side_edgeuse_at_vertex(target, corner, looked_on)?;
    let fil_eu = corner
        .solver_eus
        .as_ref()
        .and_then(|eus| eus.first().copied())
        .ok_or_else(|| filleted_eus_not_given(corner))?;
    let side_faces = [face_of(target, side_eu)?, radial_face(target, side_eu)?];
    let fil_faces = [face_of(target, fil_eu)?, radial_face(target, fil_eu)?];
    let mut other_face = fil_faces[0];
    if side_faces.contains(&other_face) {
        other_face = fil_faces[1];
    }
    let surface = crate::topology::face::p2::surface(target, other_face)?
        .ok_or_else(|| face_without_surface(OP, other_face))?
        .clone_for_evaluation()?;
    let side_edge = edge_of(target, side_eu)?;
    let curve = curve_of(target, side_edge)?.clone_for_evaluation()?;
    let interval = edge::interval(target, side_edge)?;
    // the face's own surface: its trimmed-surface services come from the B-rep
    let mut services = BrepFaceServices::with_caches(target, FaceCaches::new());
    let runs_on = surface
        .simple_coincidence_checker_with_context(
            k,
            &surface.natural_uv_domain_with_nurb(k)?,
            &curve,
            &interval,
            corner.approx_tol_3d,
            false,
            [
                Some(CacheObject::Curve(side_edge)),
                Some(CacheObject::Surface(other_face)),
            ],
            None,
            &mut services,
        )?
        .is_some();
    if !runs_on
        && cliff_overflow
        && mixed_rib.is_none()
        && !both_miss
        && !concave_passes_over
        && overflow_end_turns_back_short_of_rail(
            k,
            target,
            pseudo,
            corner,
            solvers,
            fil_eu,
            miss_fv,
            side_eu,
            other_face,
            rail_face(fil_faces, side_faces),
        )?
    {
        // Not the fork's (#36005): the overflow's open end is cut by its end face continued,
        // which never closes where the side edge turns back short of the rail: the rail would
        // stop inside its face, and what the blend takes off would run round its end over the
        // whole body. The End is capped where the two come nearest, as without an overflow.
        match cap_end_whose_rail_misses_side_edge(
            k, target, pseudo, corner, solvers, fil_eu, miss_fv, side_eu,
        )? {
            MissedEnd::Capped => {
                return Ok(EndEdges::of(calc_end_cap_edges(
                    k, target, pseudo, corner, solvers,
                )?));
            }
            MissedEnd::Snapped => return Ok(EndEdges::Built),
            // the corner is as it was: left open below
            MissedEnd::Refused(_) | MissedEnd::NotTaken => {}
        }
    }
    if !runs_on && cliff_overflow {
        // The end face: the side edge's face that is neither of the fillet's side faces.
        let [first, second] = side_faces;
        let end_face = if first == other_face || fil_faces.contains(&first) {
            second
        } else {
            first
        };
        if fil_faces.contains(&end_face) {
            return Err(SolidError::blend(
                OP,
                BlendFailure::CornerShapeNotBuilt(CornerShape::EndFaceIsBlendFace),
            ));
        }
        solvers.solver_of_edgeuse(fil_eu)?;
        let vertex = corner_vertex(corner)?;
        note_open_end(fil_eu, vertex, end_face, false)?;
        if mixed_rib.is_some() {
            // the cap goes with its rib: the open end's cut bounds the blend instead
            for e in corner.edges.clone() {
                pseudo.delete_wire_fillet_edge(k, e)?;
            }
        } else {
            let rib = rib_of(end_rib)?;
            pseudo.delete_wire_fillet_edge(k, rib)?;
        }
        corner.edges.clear();
    } else if !runs_on
        && !both_miss
        && (blend_runs_out_past_vertex(k, target, corner)?
            || (end_face_runs_on_past_side_edge(
                k,
                target,
                corner,
                side_eu,
                rail_face(fil_faces, side_faces),
            )? && radius_reaching_side_edge_end(
                k, target, corner, solvers, fil_eu, side_eu, other_face,
            )?
            .0))
    {
        // Not the fork's: the end face runs on tangentially past the side edge's far end
        // (`end_face_runs_on_past_side_edge`) and the rail runs past that end
        // (`radius_reaching_side_edge_end`; a rail that misses its side edge short of it
        // ends at the vertex, `cap_end_whose_rail_misses_side_edge`): the end rib is
        // deleted and the global merge cuts the round where it meets the end face and its
        // continuation, as WR-303's did.
        // Not where the rail, run on past the end of its side edges, runs into the part
        // (#21936): nothing ends the blend there, and it is refused as the fork refuses a
        // rail past its side edge's end.
        if let Some(refusal) = run_on_into_the_part(
            k,
            target,
            corner,
            solvers,
            fil_eu,
            side_eu,
            other_face,
            rail_face(fil_faces, side_faces),
        )? {
            return Ok(EndEdges::Refused(refusal));
        }
        let rib = rib_of(end_rib)?;
        pseudo.delete_wire_fillet_edge(k, rib)?;
        corner.edges.clear();
        return Ok(EndEdges::GlobalMerge);
    } else if !runs_on
        && !both_miss
        && rail_rolls_on_past_side_edge(
            k,
            target,
            corner,
            side_eu,
            rail_face(fil_faces, side_faces),
        )?
        && end_section_rolls_over(
            k,
            target,
            pseudo,
            solvers,
            fil_eu,
            other_face,
            rail_face(fil_faces, side_faces),
            other_end,
        )?
    {
        // Not the fork's (#15767): the rail runs past P because the rail's face runs on
        // tangentially there; it rolls over that edge onto the face beyond and ends on its
        // edge with the end face, which `ProcessRollOver` solves after the corners' edges
        // (the TangentRollover corner vertex, recomputed there). A straight side edge gives
        // the rail an end on its line past P until then, and the end rib is built to it; a
        // curved one gives none (`NoIntRailEu`, no point), and the rib waits (#38477)
        return Ok(if pseudo.fillet_vertex(miss_fv)?.is_processed() {
            EndEdges::Built
        } else {
            EndEdges::AwaitsRollover(miss_fv)
        });
    } else if !runs_on && !both_miss {
        // Not the fork's (#24374): a rail rolled onto a sharp edge R of its face (#24403's
        // edge contact) ends where R ends on the end face, at the side edge's far end P
        // (`end_rail_on_rolled_edge_end`): the End is on its end face as usual. Only an End with
        // its one end rib, as the cap there was (not an end on more than one end face)
        if !(misses[0] && misses[1])
            && end_rib.is_some()
            && !on_end_faces
            && end_rail_on_rolled_edge_end(
                k, target, pseudo, corner, solvers, fil_eu, miss_fv, side_eu,
            )?
        {
            return Ok(EndEdges::Built);
        }
        // The rail runs past its side edge's far end P onto the faces beyond (or misses a
        // side edge whose far end lies back on G). Refused, naming the largest radius whose
        // rail still reaches its side edge; when both rails missed their side edges, take
        // the smaller limit of the two.
        let first =
            end_refusal_past_side_edge(k, target, corner, solvers, fil_eu, side_eu, other_face);
        // Not the fork's: nor is it refused for its size where the round facing it across the
        // side edge is this one carried on: the two meet behind the notch that parts them. A
        // walk or evaluation that fails in telling leaves the refusal for its size standing.
        let carried_on = matches!(first, Ok(Some(_)))
            && facing_round_is_this_one_carried_on(k, target, pseudo, solvers, fil_eu, miss_fv)
                .unwrap_or(false);
        if (matches!(first, Ok(None)) || carried_on) && !(misses[0] && misses[1]) {
            // Not the fork's: the rail misses its side edge without
            // running past its far end: the side edge dips towards the round and turns back
            // short of the rail, so the round run on past the vertex never leaves the part
            // through the end face. The End is cut square to its edge at the vertex or at the
            // side edge's nearest approach instead.
            let ended = cap_end_whose_rail_misses_side_edge(
                k, target, pseudo, corner, solvers, fil_eu, miss_fv, side_eu,
            )
            .and_then(|end| {
                Ok(match end {
                    MissedEnd::Capped => {
                        match calc_end_cap_edges(k, target, pseudo, corner, solvers)? {
                            Some(refusal) => MissedEnd::Refused(refusal),
                            None => MissedEnd::Capped,
                        }
                    }
                    end => end,
                })
            });
            let ended = match ended {
                // an End carried on that fails is refused for its size, as it was
                Err(e) if carried_on && !e.is_unported_or_cancelled() => MissedEnd::NotTaken,
                ended => ended?,
            };
            match ended {
                MissedEnd::Capped | MissedEnd::Snapped => {
                    // and so is one whose blend fails in a later step
                    if carried_on {
                        corner.refusal_carried_past = first.ok().flatten();
                    }
                    return Ok(EndEdges::Built);
                }
                // the size named above builds; this one's is only the same edge's estimate
                MissedEnd::Refused(_) if carried_on => {}
                MissedEnd::Refused(refusal) => return Ok(EndEdges::Refused(refusal)),
                MissedEnd::NotTaken => {}
            }
        }
        let mut refusal = first.and_then(|found| {
            found.ok_or_else(|| unbuildable(OP, CornerStep::EndRailNotPastSideEdge))
        });
        if refusal
            .as_ref()
            .err()
            .is_some_and(SolidError::is_unported_or_cancelled)
        {
            return refusal.map(EndEdges::Refused);
        }
        if misses[0] && misses[1] {
            let second_fv = if miss_fv == start_fv {
                end_fv
            } else {
                start_fv
            };
            let second_record = pseudo.fillet_vertex(second_fv)?;
            if second_record.point_class() == PointClassType::Edgeuse {
                if let Some(EntityRef::Edgeuse(second_eu)) = second_record.point_class_object() {
                    let second_side_faces =
                        [face_of(target, second_eu)?, radial_face(target, second_eu)?];
                    let second_other = if second_side_faces.contains(&fil_faces[0]) {
                        fil_faces[1]
                    } else {
                        fil_faces[0]
                    };
                    let second_rail = rail_face(fil_faces, second_side_faces);
                    let second_continues =
                        end_face_runs_on_past_side_edge(k, target, corner, second_eu, second_rail)?;
                    if !second_continues {
                        match refuse_end_past_side_edge(
                            k,
                            target,
                            corner,
                            solvers,
                            fil_eu,
                            second_eu,
                            second_other,
                        ) {
                            Ok(second) => {
                                if !refusal.as_ref().is_ok_and(|first| first.fit <= second.fit) {
                                    refusal = Ok(second);
                                }
                            }
                            Err(e) if e.is_unported_or_cancelled() => return Err(e),
                            Err(_) => {}
                        }
                    }
                }
            }
        }
        return refusal.map(EndEdges::Refused);
    }
    Ok(EndEdges::Built)
}

/// Not the fork's (T-6526): the refusal of [`calc_end_edge_geom`]'s End of mixed convexity (an
/// end rib that is a side face's, then the cap's two edges) outside a cliff overflow, where a
/// rail end of the rib missed its side edge and that side edge is smooth at the corner's vertex
/// (the rail's face F runs on tangentially into the end face across it). The ball touching F
/// at a point of that edge and touching the fillet's other face G is the round there; the
/// largest along the edge ([`max_ball_over_side_edge`], less the open margin) is the largest
/// radius whose rail still reaches the edge. `None` where the End is not of that kind, no rail
/// end missed, the side edge is not smooth there, or no ball along the edge is smaller than
/// the round (the rail does not miss it for its size).
///
/// # Errors
/// Those of the lookups, the tangency test and [`max_ball_over_side_edge`].
fn refuse_mixed_end_past_smooth_side_edge(
    k: &Kernel,
    target: &mut Brep,
    pseudo: &FilletBrep,
    corner: &FilletCorner,
    solvers: &dyn SweptSolvers,
    end: super::BlendEnd,
) -> Result<Option<EndRefusal>> {
    let (Some(&rib), Some(vertex)) = (corner.edges.first(), corner.vertex) else {
        return Ok(None);
    };
    if end != super::BlendEnd::OnEndFace
        || corner.edges.len() != 3
        || !corner.foot_ribs.is_empty()
        || pseudo.fillet_edge(rib)?.fillet_edge_type() != FilletEdgeType::FilletXSideFace
    {
        return Ok(None);
    }
    let Some(fil_eu) = corner.solver_eus.as_deref().and_then(<[_]>::first).copied() else {
        return Ok(None);
    };
    let (start, finish) = edge_ends(pseudo, rib)?;
    for fv in [start, finish] {
        let record = pseudo.fillet_vertex(fv)?;
        if record.status() != FilStatus::NoIntRailEu
            || record.point_class() != PointClassType::Edgeuse
        {
            continue;
        }
        let Some(EntityRef::Edgeuse(looked_on)) = record.point_class_object() else {
            continue;
        };
        let side_eu = side_edgeuse_at_vertex(target, corner, looked_on)?;
        let tol_deg = rad_to_deg(corner.tangency_tol_radians);
        if !check_tangential_edgeuse_at_vertex(k, target, side_eu, vertex, tol_deg)? {
            continue;
        }
        let side_faces = [face_of(target, side_eu)?, radial_face(target, side_eu)?];
        let mut other_face = face_of(target, fil_eu)?;
        if side_faces.contains(&other_face) {
            other_face = radial_face(target, fil_eu)?;
        }
        let Some(fit) = max_ball_over_side_edge(k, target, solvers, fil_eu, side_eu, other_face)?
        else {
            continue;
        };
        return Ok(Some(EndRefusal {
            comment: describe_end_past_smooth_side_edge(fit),
            fit,
            edge: eu1::edge(target, fil_eu)?,
            reason: None,
            narrow_end_face: None,
        }));
    }
    Ok(None)
}

/// The words of [`refuse_mixed_end_past_smooth_side_edge`]'s refusal.
#[must_use]
pub fn describe_end_past_smooth_side_edge(fit: f64) -> String {
    format!(
        "Fillet Error: the round's contact line misses the edge where its face runs on tangentially into the end face: a radius below {} fits",
        c_general(fit, 0, 6)
    )
}

/// The other rail's end for `calc_end_edge_geom`'s roll-over test: of the End's rail ends
/// `start_fv` and `end_fv` (`misses[0]` and `misses[1]` say whether each missed its side
/// edge), the one that is not `miss_fv`, or `None` where it missed its side edge too (a
/// second miss, which only a cliff overflow's `both_miss` handles): the roll-over is proven
/// for `miss_fv`'s rail only.
fn other_rail_end(
    miss_fv: VertexId,
    start_fv: VertexId,
    end_fv: VertexId,
    misses: [bool; 2],
) -> Option<VertexId> {
    if miss_fv == start_fv {
        (!misses[1]).then_some(end_fv)
    } else {
        (!misses[0]).then_some(start_fv)
    }
}

/// Not the fork's (#24374): an End on its end face E whose rail on F rolled off F onto a sharp
/// convex edge R of F (#24403's edge contact, [`FilletSolver::rolled_edges`]: the ball rolls on
/// R itself) and was found nowhere on F's side edge (`miss_fv`, `side_eu`). The round's
/// contact line on that side is R, so the round passes through R; where R ends at the side
/// edge's far end P, which lies on E as the side edge does, the round meets E at P and the
/// rail ends there. Its end is placed at P (on the side edge, at P's parameter), as an end the
/// side edge touches is (`MissedEnd::Snapped`), and the End is on E as usual: its rib S ∩ E
/// runs from the other rail's end to P.
///
/// The rail's end is looked for as the ball's contact on the side edge, which a contact held
/// on R meets only at the side edge's end, where R's support ends; and the tests that follow
/// judge the rail from that support, whose point is R's at every angle of its fan, so a ball
/// dropped at P takes whichever normal of the fan the drop gives: the rail was taken as
/// running past P (the fan's normal F's) or as grazing the side edge (the round through P, a
/// cap of no depth), and refused both ways. A concave round's End of mixed convexity (its end
/// rib and the cap's two edges: the round on the L wall, the strip, the lobes) asks it first,
/// before the refusal of a rail passing over its side edge of the other convexity, which judges
/// the ball by F's offset surface (R's pipe) and names the round's own radius less the part's
/// tolerance; the End is then built as one whose rail reaches its side edge.
///
/// Placed only where the traced rail comes to P within the bound the roll-over proves a rail
/// on the edge it rolled onto by (the solver's tolerance and twice R's zone, as its
/// `rail_on_edge` does): a rail ending short of P is left to the tests that follow. Returns
/// whether it was placed; not where no rail of the solver rolled onto an edge or this one did
/// not, the rail's end was not looked for on its side edge, F is not bounded by both R and the
/// side edge, R does not end at the side edge's end away from the corner's vertex, or the rail
/// does not come to it.
///
/// # Errors
/// `SM_ERR_NULL_POINTER` without the solver, its edge use, the rail's edge or curve or the side
/// edge's curve; those of the topology lookups and the drops.
#[allow(clippy::too_many_arguments)]
fn end_rail_on_rolled_edge_end(
    k: &Kernel,
    target: &Brep,
    pseudo: &mut FilletBrep,
    corner: &FilletCorner,
    solvers: &dyn SweptSolvers,
    fil_eu: EdgeuseId,
    miss_fv: VertexId,
    side_eu: EdgeuseId,
) -> Result<bool> {
    use crate::blend::fillet_geom::p4::set_vertex_point;

    let fs = solvers.solver_of_edgeuse(fil_eu)?;
    if fs.rolled_edges.iter().all(Option::is_none)
        || pseudo.fillet_vertex(miss_fv)?.fillet_vertex_type() != FilletVertexType::RailXEdgeuse
    {
        return Ok(false);
    }
    let rail_index = match pseudo.rail_index_of_vertex(fs.first_fillet_geom()?, Some(miss_fv)) {
        Ok(index) => index,
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Err(_) => return Ok(false),
    };
    let Some(rolled) = fs.rolled_edges.get(rail_index).copied().flatten() else {
        return Ok(false);
    };
    // F, the face the rail rolled off: bounded by R and by the side edge
    let rail_face = face_of(target, solver_edgeuse(fs, rail_index)?)?;
    let side_edge = edge_of(target, side_eu)?;
    if rolled.edge == side_edge
        || !edge::faces(target, side_edge, None)?.contains(&rail_face)
        || !edge::faces(target, rolled.edge, None)?.contains(&rail_face)
    {
        return Ok(false);
    }
    // P: the side edge's end away from the corner's vertex, an end of R
    let rolled_ends = [
        edge::start_vertex(target, rolled.edge)?,
        edge::end_vertex(target, rolled.edge)?,
    ];
    // without the corner's vertex, the far end can't be told from the near one
    if corner.vertex.is_none() {
        return Ok(false);
    }
    let Some(far) = [
        edge::start_vertex(target, side_edge)?,
        edge::end_vertex(target, side_edge)?,
    ]
    .into_iter()
    .flatten()
    .find(|&v| Some(v) != corner.vertex && rolled_ends.contains(&Some(v))) else {
        return Ok(false);
    };
    let p = vertex::point(target, far)?;
    // the traced rail comes to P
    let rail = rail_edge_at(pseudo, miss_fv)?;
    let rail_curve = edge::curve(pseudo.brep(), rail)?.ok_or_else(nul)?;
    let on_rail = rail_curve.drop_point(
        k,
        &rail_curve.natural_interval(),
        p,
        None,
        BIG_DOUBLE,
        None,
        SolverOperation::Minimize,
    )?;
    let tolerance = target.tolerance();
    let zone = tolerance.max(edge::tolerance(target, rolled.edge)?);
    // rounded up: the sum and the product, gamma_2
    let reach =
        (fs.approx_tol_3d.max(tolerance) + 2.0 * zone) * (1.0 + crate::nurbs::math::gamma(2));
    if !on_rail.success
        || !reach.is_finite()
        || on_rail.distance.is_nan()
        || on_rail.distance > reach
    {
        return Ok(false);
    }
    // P's parameter on the side edge
    let on_side = curve_of(target, side_edge)?.drop_point(
        k,
        &edge::interval(target, side_edge)?,
        p,
        None,
        BIG_DOUBLE,
        None,
        SolverOperation::Minimize,
    )?;
    if !on_side.success {
        return Ok(false);
    }
    set_vertex_point(pseudo.brep_mut(), miss_fv, p)?;
    let record = pseudo.fillet_vertex_mut(miss_fv)?;
    record.set_original_t_param(on_side.parameter);
    record.set_status(FilStatus::Processed);
    Ok(true)
}

/// A defect where the topology, solver or geometry the capped End reads is missing, though
/// the corner it works on was built with it.
fn nul() -> SolidError {
    missing_defect(
        OP,
        "the capped End reads topology, a solver or geometry its corner was built with",
    )
}

/// The pseudo-B-rep's rail edge at the corner's rail end `fv`.
fn rail_edge_at(pseudo: &FilletBrep, fv: VertexId) -> Result<EdgeId> {
    for e in vertex::edges(pseudo.brep(), fv, None)? {
        if pseudo.fillet_edge(e)?.fillet_edge_type() == FilletEdgeType::Rail {
            return Ok(e);
        }
    }
    Err(nul())
}

/// Not the fork's (#36005): whether an End of a cliff overflow is one that
/// [`cap_end_whose_rail_misses_side_edge`] ends: its rail misses its side edge without running
/// past that edge's far end, the side edge turning back short of the rail (its point nearest
/// the rail lies inside it, as a straight side beside an arc's rail has it), and neither the
/// blended edge, the end face nor the rail's face runs on tangentially there. The rail lies on
/// its face where the two come nearest: a rail on the edge's other side is off the face, the
/// blend takes the whole face there, no cap's edge on the face reaches the rail, and the end
/// face continued closes the open end (#39682). An End another
/// blend's End faces is left to the overflow's open end, as is one whose rail cannot be placed
/// and one whose side edge is nearest the rail at one of its ends (an earlier chamfer's edge
/// beside a chamfer's rail, `neighbouring_unequal_chamfers_build_in_either_history_order`).
///
/// # Errors
/// Those of the topology walks and the tangency tests; those of the drop of the rail's point
/// onto its face and its classification there; a cancelled or unported rail solve.
#[allow(clippy::too_many_arguments)] // the End's topology, as `calc_end_edge_geom` holds it
fn overflow_end_turns_back_short_of_rail(
    k: &Kernel,
    target: &mut Brep,
    pseudo: &FilletBrep,
    corner: &FilletCorner,
    solvers: &dyn SweptSolvers,
    fil_eu: EdgeuseId,
    miss_fv: VertexId,
    side_eu: EdgeuseId,
    other_face: FaceId,
    rail_face: FaceId,
) -> Result<bool> {
    if pseudo.fillet_vertex(miss_fv)?.facing_end.is_some() {
        return Ok(false);
    }
    // Q, the side edge's point nearest the rail, inside the edge: not one of its ends
    let side_edge = eu1::edge(target, side_eu)?.ok_or_else(nul)?;
    let rail_curve = edge::curve(pseudo.brep(), rail_edge_at(pseudo, miss_fv)?)?
        .ok_or_else(nul)?
        .clone();
    let side_curve = edge::evaluation_curve(target, side_edge)?.ok_or_else(nul)?;
    let side_ivl = edge::interval(target, side_edge)?;
    let Some((_, t_q)) = nearest_approach(k, &rail_curve, &side_curve, &side_ivl)? else {
        return Ok(false);
    };
    let q = side_curve.evaluate_point(k, t_q)?;
    for end in [side_ivl.min(), side_ivl.max()] {
        if side_curve.evaluate_point(k, end)?.distance(q) <= corner.approx_tol_3d {
            return Ok(false);
        }
    }
    if blend_runs_out_past_vertex(k, target, corner)?
        || end_face_runs_on_past_side_edge(k, target, corner, side_eu, rail_face)?
        || rail_rolls_on_past_side_edge(k, target, corner, side_eu, rail_face)?
    {
        return Ok(false);
    }
    // T, the rail's point nearest the side edge: on the rail's face, or past the edge, off it.
    // The rail approximates the contact line, so T is judged by its foot on the face's surface
    let nearest_on_rail = rail_curve.evaluate_point(k, rail_gap(k, &rail_curve, q)?.1)?;
    let surface = crate::topology::face::p2::surface(target, rail_face)?
        .ok_or_else(|| face_without_surface(OP, rail_face))?
        .clone_for_evaluation()?;
    let foot = surface.drop_point::<NoObject>(
        k,
        nearest_on_rail,
        &surface.natural_uv_domain_with_nurb(k)?,
        &DropPointOptions::default(),
    )?;
    // (a drop that fails says nothing about T)
    if foot.success {
        let foot = surface.evaluate_point(k, foot.result_uv)?;
        let zone = zone_tol3d(k, target.face(rail_face)?.tolerance);
        let mut on = PointClassification::new(zone);
        point_3d_classify(
            k,
            target,
            rail_face,
            foot,
            zone,
            true,
            &mut on,
            Point3dClassifyOptions::default(),
        )?;
        if on.point_class() == PointClassType::Unknown {
            return Ok(false);
        }
    }
    match radius_reaching_side_edge_end(k, target, corner, solvers, fil_eu, side_eu, other_face) {
        Ok((past, _)) => Ok(!past),
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Err(_) => Ok(false),
    }
}

/// What [`cap_end_whose_rail_misses_side_edge`] made of the End.
#[derive(Debug, Clone, PartialEq)]
enum MissedEnd {
    /// Not this construction's case: the corner is as it was.
    NotTaken,
    /// The side edge comes within the corner's tolerance of the rail: the rail's end is
    /// placed there, and the End is on its end face as usual.
    Snapped,
    /// Capped, at the vertex or at the crest past it ([`super::BlendEnd::Capped`]): the
    /// cap's edges are still to be computed (`calc_end_cap_edges`).
    Capped,
    /// Refused: the side edge misses the rail by less than the cap can be built from (the
    /// round dips under the edge by less than the kernel's tolerance at the crest), naming the
    /// radius whose rail the edge reaches.
    Refused(EndRefusal),
}

/// Whether the round facing the End of `miss_fv` across its side edge (its
/// [`facing_end`](crate::blend::fillet_geom::p1::FilletVertex::facing_end)) is this End's own
/// round carried on past the vertex: a constant round of an arc of a circle whose rail turns
/// about that circle's axis, facing itself (the rim of a boss, a notch cut into it) or a round
/// on another arc of the same circle that runs on along the same face, and on its other side
/// along the same face or the same cylinder or cone ([`one_wall`]), with the same two sizes,
/// each on the same side. The two are then one surface, whose rails and whose sections with the
/// end face meet where the side edge comes nearest the rail. Any other pair (an ellipse's ends,
/// two sizes, a chamfer of two distances turned over from one arc to the next, a cylinder's rim
/// facing a cone's on one circle) would leave a piece of the wall between them.
///
/// Every curve taken for a circle is proved one over its whole length ([`circle_of`]); one that
/// is not proved is `false`.
///
/// The kind of section is not compared: one operation gives all its edges one kind
/// (`solidcore-ops`' `prepare` takes one `Section`), so a round never faces a chamfer here.
///
/// # Errors
/// Those of the topology walks, the evaluations and the solvers (its caller reads an error as
/// `false`).
fn facing_round_is_this_one_carried_on(
    k: &Kernel,
    target: &Brep,
    pseudo: &FilletBrep,
    solvers: &dyn SweptSolvers,
    fil_eu: EdgeuseId,
    miss_fv: VertexId,
) -> Result<bool> {
    let Some(far) = pseudo.fillet_vertex(miss_fv)?.facing_end else {
        return Ok(false);
    };
    if solvers.offset_radii_can_change(fil_eu)? {
        return Ok(false);
    }
    let own = edge_of(target, fil_eu)?;
    let solver = solvers.solver_of_edgeuse(fil_eu)?;
    let tol = solver.approx_tol_3d;
    let circle = |e: EdgeId| -> Result<Option<(Point3, Vec3, f64)>> {
        edge::curve(target, e)?.map_or(Ok(None), |c| circle_of(k, c, tol))
    };
    let Some((centre, axis, radius)) = circle(own)? else {
        return Ok(false);
    };
    let rail = edge::curve(pseudo.brep(), rail_edge_at(pseudo, miss_fv)?)?.ok_or_else(nul)?;
    let turns = circle_of(k, rail, tol)?.is_some_and(|(c, a, r)| {
        (c - centre).cross(axis).length() <= tol && a.cross(axis).length() * r <= tol
    });
    if !turns {
        return Ok(false);
    }
    let (start, end) = edge::start_end_vertices(target, own)?;
    if start == Some(far) || end == Some(far) {
        return Ok(true);
    }
    // each side of a blend: the face it runs along and that face's surface offset by its size
    let sides = |s: &FilletSolver| -> Result<[(FaceId, OffsetSurface); 2]> {
        let side = |i: usize| -> Result<(FaceId, OffsetSurface)> {
            let [eu0, eu1] = s.edgeuses;
            let eu = if i == 0 { eu0 } else { eu1 }.ok_or_else(nul)?;
            let slot = s.surface(i)?.ok_or_else(nul)?;
            Ok((face_of(target, eu)?, slot.surface.surface.clone()))
        };
        Ok([side(0)?, side(1)?])
    };
    let own_sides = sides(solver)?;
    let reach = Vec3::new(1.0, 1.0, 1.0)
        * own_sides
            .iter()
            .fold(radius, |r, (_, s)| r + s.offset_distance().abs());
    let region = Extent3d::from_points(centre - reach, centre + reach);
    let runs_on = |other: [&(FaceId, OffsetSurface); 2]| -> Result<bool> {
        let mut shared = false;
        for ((f, own), (g, other)) in own_sides.iter().zip(other) {
            let (r, s) = (own.offset_distance().abs(), other.offset_distance().abs());
            #[allow(clippy::neg_cmp_op_on_partial_ord)] // refuses NaN too
            if !((r - s).abs() <= EFF_ZERO * (1.0 + r)) {
                return Ok(false);
            }
            if f == g {
                shared = true;
            } else if !one_wall(k, [own, other], centre, axis, &region, tol)? {
                return Ok(false);
            }
        }
        Ok(shared)
    };
    for e in vertex::edges(target, far, None)? {
        let on_it = circle(e)?.is_some_and(|(c, a, r)| {
            c.distance(centre) <= tol
                && (r - radius).abs() <= tol
                && a.cross(axis).length() * radius <= tol
        });
        let Some(eu) = eu1::primary_edgeuse(target, e)?.filter(|_| on_it) else {
            continue;
        };
        // the edge's solver is kept under one of its uses, on either side of either face; an
        // edge without one is not blended
        let radial = eu1::radial(target, eu)?;
        let mates = [
            eu1::mate(target, eu)?,
            radial.map_or(Ok(None), |r| eu1::mate(target, r))?,
        ];
        for eu in [Some(eu), radial].into_iter().chain(mates).flatten() {
            let Ok(other) = solvers.solver_of_edgeuse(eu) else {
                continue;
            };
            let [a, b] = &sides(other)?;
            if !solvers.offset_radii_can_change(eu)? && (runs_on([a, b])? || runs_on([b, a])?) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// The circle `curve` runs on, as (centre, axis, radius): `None` unless it is one by definition
/// or every point of it is proved within `tol` of one ([`on_circle`]), however it is stored (a rim
/// its cylinder's seam parts keeps B-spline arcs). The samples of [`Curve::is_arc`] only name
/// the circle to prove.
///
/// # Errors
/// Those of the arc test and of [`on_circle`].
fn circle_of(k: &Kernel, curve: &Curve, tol: f64) -> Result<Option<(Point3, Vec3, f64)>> {
    let Some((at, radius, _, _)) = curve.is_arc(k, 11, tol)? else {
        return Ok(None);
    };
    let (centre, axis) = (at.origin(), at.z_axis());
    let proved = match curve.kind() {
        CurveKind::Ellipse(e) if e.is_circle() => true,
        _ => match curve.b_spline_base().and_then(|b| b.gw_nurb()) {
            Some(nurb) => on_circle(k, nurb, centre, axis, radius, tol)? == OnCircle::Within,
            None => false,
        },
    };
    Ok(proved.then_some((centre, axis, radius)))
}

/// Whether the walls two blends of one rim run along are one cylinder or one cone within `tol`
/// inside `region`
/// ([`same_analytic_surface`](crate::surface::surface::Surface::same_analytic_surface)), each blend
/// on the same side of it: the
/// two offset surfaces lie both towards the rim's axis (through `centre` along `axis`) or both
/// away from it. `false` for any other kind of wall.
///
/// # Errors
/// Those of the evaluations.
fn one_wall(
    k: &Kernel,
    walls: [&OffsetSurface; 2],
    centre: Point3,
    axis: Vec3,
    region: &Extent3d,
    tol: f64,
) -> Result<bool> {
    let [a, b] = walls.map(OffsetSurface::base_surface);
    if !matches!(a.kind(), SurfaceKind::Cone(_))
        || a.same_analytic_surface(b, tol, region) != Some(true)
    {
        return Ok(false);
    }
    // a cone's normal is nowhere along its axis, so one point tells the side
    let outward = |wall: &OffsetSurface| -> Result<f64> {
        let uv = wall.natural_uv_domain().evaluate(0.5, 0.5);
        let at = wall.base_surface().evaluate_point(k, uv)?;
        let from = at - centre;
        Ok((wall.evaluate_point(k, uv)? - at).dot(from - axis * from.dot(axis)))
    };
    let [a, b] = walls;
    Ok(outward(a)? * outward(b)? > 0.0)
}

/// The reason of [`MissedEnd::Refused`]: an end face whose edge misses the rail by `gap`,
/// naming the radius `fit` whose rail it reaches.
#[must_use]
pub fn describe_end_edge_grazing_rail(gap: f64, fit: f64) -> String {
    format!(
        "Fillet Error: the end face's edge comes within {} of the round's contact line without reaching it, too close for the round's end cap to have any thickness: a radius below {} reaches it",
        c_general(gap, 0, 6),
        c_general(fit, 0, 6)
    )
}

/// The solvers of a corner's End as the fillet edges' context: a solver by its id, no
/// extended surfaces (a capped End's rib on the end face meets that face as it is), and no
/// rail/rail solve.
struct SweptEdgeContext<'a>(&'a dyn SweptSolvers);

impl crate::blend::fillet_geom::p5::FilletEdgeContext for SweptEdgeContext<'_> {
    fn solver(&self, id: FilletSolverId) -> Result<&FilletSolver> {
        self.0.solver(id)
    }
    fn extended_surface(
        &self,
        _corner: &FilletCorner,
        _face: FaceId,
    ) -> Result<Option<&crate::surface::surface::Surface>> {
        Ok(None)
    }
    fn solver_pair_ops_mut(
        &mut self,
        _id1: FilletSolverId,
        _id2: FilletSolverId,
    ) -> Result<(
        &mut dyn crate::blend::fillet_solver::p1::FilletSolverOps,
        &mut dyn crate::blend::fillet_solver::p1::FilletSolverOps,
    )> {
        Err(SolidError::invalid_input(
            OP,
            "an End's edges make no rail/rail solve",
        ))
    }
}

/// The distance of `p` from the rail `curve` and the parameter of its foot there.
fn rail_gap(k: &Kernel, curve: &Curve, p: Point3) -> Result<(f64, f64)> {
    let ivl = curve.natural_interval();
    let d = curve.drop_point(
        k,
        &ivl,
        p,
        None,
        BIG_DOUBLE,
        None,
        SolverOperation::Minimize,
    )?;
    Ok(if d.success {
        (d.distance, d.parameter)
    } else {
        (BIG_DOUBLE, ivl.min())
    })
}

/// Not the fork's (#32020): the pieces the side edge of `side_eu` is split into by seams
/// ([`side_edgeuse_across_seam_vertex`]), walked both ways from `side_eu`, any one of them,
/// which comes first.
///
/// # Errors
/// Those of the topology walk.
fn side_edge_pieces(
    k: &Kernel,
    target: &mut Brep,
    corner: &FilletCorner,
    side_eu: EdgeuseId,
) -> Result<Vec<EdgeId>> {
    let tol_deg = rad_to_deg(corner.tangency_tol_radians);
    let first = eu1::edge(target, side_eu)?.ok_or_else(nul)?;
    let mut pieces = vec![first];
    let (start, end) = edge::start_end_vertices(target, first)?;
    for way in [start, end].into_iter().flatten() {
        let (mut eu, mut at) = (side_eu, way);
        for _ in 0..SIDE_EDGE_CHAIN_STEPS {
            let Some(next) = side_edgeuse_across_seam_or_split_vertex(k, target, eu, at, tol_deg)?
            else {
                break;
            };
            let e = eu1::edge(target, next)?.ok_or_else(nul)?;
            if pieces.contains(&e) {
                break;
            }
            pieces.push(e);
            (eu, at) = (
                next,
                edge::other_vertex(target, e, Some(at))?.ok_or_else(nul)?,
            );
        }
    }
    Ok(pieces)
}

/// Where the curve `side_curve`, over `side_ivl`, comes nearest the rail: the distance and the
/// parameter there, from the nearest of [`NEAREST_APPROACH_SAMPLES`] samples by the golden
/// section between its neighbours. `None` where no sample has a foot on the rail.
///
/// # Errors
/// Those of the evaluations.
fn nearest_approach(
    k: &Kernel,
    rail_curve: &Curve,
    side_curve: &Curve,
    side_ivl: &Extent1d,
) -> Result<Option<(f64, f64)>> {
    let gap_at = |t: f64| -> Result<f64> {
        Ok(rail_gap(k, rail_curve, side_curve.evaluate_point(k, t)?)?.0)
    };
    let mut best = (BIG_DOUBLE, side_ivl.min());
    let mut lo = side_ivl.min();
    let mut hi = side_ivl.max();
    let step = (side_ivl.max() - side_ivl.min()) / (NEAREST_APPROACH_SAMPLES as f64);
    for i in 0..=NEAREST_APPROACH_SAMPLES {
        let t = (side_ivl.min() + step * (i as f64)).min(side_ivl.max());
        let gap = gap_at(t)?;
        if gap < best.0 {
            best = (gap, t);
            lo = (t - step).max(side_ivl.min());
            hi = (t + step).min(side_ivl.max());
        }
    }
    if best.0 >= BIG_DOUBLE {
        return Ok(None);
    }
    let gold = 0.5 * (5.0_f64.sqrt() - 1.0);
    let mut c = hi - gold * (hi - lo);
    let mut e = lo + gold * (hi - lo);
    let (mut at_c, mut at_e) = (gap_at(c)?, gap_at(e)?);
    for _ in 0..END_FACE_SOLVE_STEPS {
        if at_c <= at_e {
            hi = e;
            e = c;
            at_e = at_c;
            c = hi - gold * (hi - lo);
            at_c = gap_at(c)?;
        } else {
            lo = c;
            c = e;
            at_c = at_e;
            e = lo + gold * (hi - lo);
            at_e = gap_at(e)?;
        }
    }
    Ok(Some(if at_c <= at_e { (at_c, c) } else { (at_e, e) }))
}

/// Samples of the side edge the search for its nearest approach to the rail starts from.
const NEAREST_APPROACH_SAMPLES: usize = 64;

/// Not the fork's: an End on its end face, of one convexity, whose
/// rail on a face F was looked for on F's side edge and found nowhere on it (`miss_fv`, the
/// fork's `SM_FV_NO_INT_RAIL_EU`), the rail not running past the side edge's far end either
/// (`radius_reaching_side_edge_end`). The side edge then leaves the vertex towards the round
/// (a lobe's spline dipping inside its arc's circle) and turns back before it reaches the
/// rail, so the round run on past the vertex, trimmed by the end face E along S ∩ E as an End
/// on its end face is (`docs/generic-blend.md` §3.4: the blend kept, trimmed at the face
/// beyond), never leaves the part through E: S ∩ E is an arch from the other rail's end A
/// that rises towards F's rail and falls back without reaching it, and the trim never closes.
///
/// The End is the same run-on, closed where the arch is nearest the rail: at the station T
/// of F's rail nearest the side edge the round is cut square to its centre line, by the plane
/// P through T. The rail ends at T, S ∩ E ends at the arch's crest D = S ∩ E ∩ P, and the cap
/// is the planar face D, T, Q (Q the side edge's crossing with P): its edges S ∩ P, F ∩ P and
/// E ∩ P. All exact or certified: the fillet surface's sections and traces. The volume
/// removed is continuous with the End on its end face: as the side edge dips to the rail the
/// cap shrinks to nothing and the rail's end goes to Q. Where the side edge touches the rail
/// within the corner's tolerance the rail ends there (`MissedEnd::Snapped`); where it misses
/// by more but the round dips under the edge by less than the tolerance at the crest (the
/// cap would be thinner than the kernel builds; a band of the edge's position as wide as the
/// square root of twice the radius times the tolerance), the End is refused naming the
/// radius whose rail the edge reaches (`MissedEnd::Refused`). Where the side edge is nearest the rail at the
/// vertex itself (it does not dip), P is the plane through the vertex square to the edge and
/// the cap is the smooth End's (`FilletCorner::make_end_at_smooth_vertex`): both rails end on
/// P and the cap's edges run to the vertex.
///
/// The corner's topology is remade here, after its vertices' pass; the End becomes
/// [`super::BlendEnd::Capped`], the caller computes the cap's edges (`calc_end_cap_edges`),
/// and the ribs are the round's sections (`CalcFilletIntSideFace`: S ∩ E, computed here
/// before the cap is the corner's, and S ∩ P on `end_cap`).
///
/// [`MissedEnd::NotTaken`], the corner untouched, where the construction does not apply or
/// is not proved right: an End of mixed convexity or on more than one end face; a side edge
/// the blended edge runs on into tangentially (the smooth End's); a rail end placed
/// elsewhere than on its side edge; the traced rail meeting the side edge after all (the
/// rail's solve missed a crossing the exact curves have: a defect, not this construction's
/// case); or a crest, a crossing or a section that is not found.
///
/// # Errors
/// `SM_ERR_NULL_POINTER` without the corner's vertex, solver, faces, rails or curves; those
/// of the convexity test, the curve intersections, the drops, the cap's construction and the
/// pseudo-topology operations.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)] // one construction, its cases in order
fn cap_end_whose_rail_misses_side_edge(
    k: &mut Kernel,
    target: &mut Brep,
    pseudo: &mut FilletBrep,
    corner: &mut FilletCorner,
    solvers: &dyn SweptSolvers,
    fil_eu: EdgeuseId,
    miss_fv: VertexId,
    side_eu: EdgeuseId,
) -> Result<MissedEnd> {
    use crate::blend::fillet_corner::topology::end_smooth::{cap_plane_through, end_cap_surface};
    use crate::blend::fillet_geom::p1::{CliffHandle, CornerLookup};
    use crate::blend::fillet_geom::p4::{rail_crossing_nearest, set_vertex_point};
    use crate::curve::curve::p8::CurveIntersectOptions;
    use crate::intersect::api_intersectors::intersect_curve_surface;

    // the same-convexity End on one end face: its rib between its two rail ends
    if corner.edges.len() != 1 || corner.vertices.len() != 2 {
        return Ok(MissedEnd::NotTaken);
    }
    let vertex = corner.vertex.ok_or_else(nul)?;
    if !same_convexity_edges(k, target, fil_eu, side_eu, vertex)? {
        return Ok(MissedEnd::NotTaken);
    }
    // not an edge the blended edge runs on into: that End's rail is expected on it, unless
    // a face of the blended edge closes to a point at the vertex (the other rail crosses
    // that face's edge onto the end face first)
    let mut closes = false;
    if let Some(all) = corner.all_eus.as_deref() {
        let tol = rad_to_deg(corner.tangency_tol_radians);
        closes = blend_face_closes_at(k, target, vertex, fil_eu, all, tol)?;
        if !closes
            && !continuing_edges(k, target, vertex, fil_eu, all, tol, &[], true, false)?.is_empty()
        {
            return Ok(MissedEnd::NotTaken);
        }
    }
    // a rail end looked for on its side edge, not one placed on an extended edge or a seam
    if pseudo.fillet_vertex(miss_fv)?.fillet_vertex_type() != FilletVertexType::RailXEdgeuse {
        return Ok(MissedEnd::NotTaken);
    }
    let solver = solvers.solver_of_edgeuse(fil_eu)?;
    let faces = [face_of(target, fil_eu)?, radial_face(target, fil_eu)?];
    let side_faces = [face_of(target, side_eu)?, radial_face(target, side_eu)?];
    // F, the missed rail's face (the side edge bounds it), and E, the end face
    let Some(&rail_face) = faces.iter().find(|f| side_faces.contains(f)) else {
        return Ok(MissedEnd::NotTaken);
    };
    let Some(&end_face) = side_faces.iter().find(|&&f| f != rail_face) else {
        return Ok(MissedEnd::NotTaken);
    };
    let tol = corner.approx_tol_3d;

    // the miss is the geometry's: the traced rail and the side edge do not meet
    let rail = rail_edge_at(pseudo, miss_fv)?;
    let rail_curve = edge::curve(pseudo.brep(), rail)?.ok_or_else(nul)?.clone();
    // the End at the side edge's other end, whose blend this one may meet (#32020)
    let facing = pseudo.fillet_vertex(miss_fv)?.facing_end;
    let pieces = if facing.is_some() {
        side_edge_pieces(k, target, corner, side_eu)?
    } else {
        vec![eu1::edge(target, side_eu)?.ok_or_else(nul)?]
    };
    // Q, the side edge's point nearest the rail, over all its pieces: where a seam lies beside
    // it, the pieces on both sides of the seam have the seam's vertex as their nearest sample
    let mut nearest: Option<(f64, f64, EdgeId)> = None;
    for piece in pieces {
        let curve = edge::evaluation_curve(target, piece)?.ok_or_else(nul)?;
        let ivl = edge::interval(target, piece)?;
        if let Some((gap, t)) = nearest_approach(k, &rail_curve, &curve, &ivl)? {
            if nearest.is_none_or(|(least, _, _)| gap < least) {
                nearest = Some((gap, t, piece));
            }
        }
    }
    let Some((_, t_q, side_edge)) = nearest else {
        return Ok(MissedEnd::NotTaken);
    };
    let side_curve = edge::evaluation_curve(target, side_edge)?.ok_or_else(nul)?;
    let side_ivl = edge::interval(target, side_edge)?;
    let crossings = rail_curve.global_curve_intersect::<NoObject>(
        k,
        &rail_curve.natural_interval(),
        &side_curve,
        &side_ivl,
        tol,
        &CurveIntersectOptions::default(),
    )?;
    if !crossings.as_slice().is_empty() {
        return Ok(MissedEnd::NotTaken);
    }

    // and T, its foot on the rail
    let q = side_curve.evaluate_point(k, t_q)?;
    let (gap, t_t) = rail_gap(k, &rail_curve, q)?;
    let t_pt = rail_curve.evaluate_point(k, t_t)?;
    let at_vertex = vertex::point(target, vertex)?;
    let corner_id = pseudo
        .fillet_vertex(miss_fv)?
        .fillet_corner()
        .ok_or_else(nul)?;
    let geom = solver.first_fillet_geom()?;

    // the side edge touches the rail, to the corner's tolerance: the rail ends there
    if gap <= tol {
        set_vertex_point(pseudo.brep_mut(), miss_fv, q)?;
        let record = pseudo.fillet_vertex_mut(miss_fv)?;
        record.set_original_t_param(t_q);
        record.set_status(FilStatus::Processed);
        return Ok(MissedEnd::Snapped);
    }

    // the side edge is nearest the rail at the vertex: the smooth End's cap, both rails
    // ending on the plane through the vertex square to the edge, its edges to the vertex;
    // where a face of the blended edge closes there, its rail ends on its edge with E and
    // the rib S ∩ E rises from there to the crest on that plane
    if q.distance(at_vertex) <= tol && !closes {
        let cap = end_cap_surface(k, target, corner, solver, fil_eu, vertex, faces)?;
        let rib = *corner.edges.first().ok_or_else(nul)?;
        let rib_start = edge::vertex(pseudo.brep(), rib)?.ok_or_else(nul)?;
        let rib_end = edge::other_vertex(pseudo.brep(), rib, Some(rib_start))?.ok_or_else(nul)?;
        if rib_start == rib_end {
            return Ok(MissedEnd::NotTaken);
        }
        let mut ends: [Option<(Point3, FaceId)>; 2] = [None, None];
        for (slot, &fv) in ends.iter_mut().zip(&[rib_start, rib_end]) {
            let rail_index = pseudo.rail_index_of_vertex(geom, Some(fv))?;
            let mut on_face = None;
            for &face in &faces {
                if solver.find_index_of_rail_on_face(target, Some(face))? == rail_index {
                    on_face = Some(face);
                }
            }
            let face = on_face.ok_or_else(nul)?;
            let curve = edge::curve(pseudo.brep(), rail_edge_at(pseudo, fv)?)?.ok_or_else(nul)?;
            let Some((_, at)) =
                rail_crossing_nearest(k, curve, &cap, at_vertex, solver.approx_tol_3d)?
            else {
                return Ok(MissedEnd::NotTaken);
            };
            *slot = Some((at, face));
        }
        let [Some((at0, face0)), Some((at1, face1))] = ends else {
            return Ok(MissedEnd::NotTaken);
        };
        if face0 == face1 {
            return Ok(MissedEnd::NotTaken);
        }
        // the end rib lies on the cap now, not on the end face (`CalcFilletIntSideFace`
        // lays its UV curve on the rib's original face)
        corner.end_cap = Some(cap);
        pseudo.fillet_edge_mut(rib)?.set_original_face(None);
        for (fv, at, face) in [(rib_start, at0, face0), (rib_end, at1, face1)] {
            set_vertex_point(pseudo.brep_mut(), fv, at)?;
            let record = pseudo.fillet_vertex_mut(fv)?;
            record.set_point_class(PointClassType::Face, Some(EntityRef::Face(face)));
            record.set_fillet_vertex_type(FilletVertexType::RailXExtendedEdgeuse);
            record.set_status(FilStatus::Processed);
        }
        let on_vertex = corner.push_end_cap_loop(
            k,
            pseudo,
            corner_id,
            vertex,
            [rib_start, rib_end],
            [face0, face1],
        )?;
        pseudo.calc_vert_on_vert(on_vertex, target)?;
        if let Some(blend) = corner.blend.as_mut() {
            blend.end = super::BlendEnd::Capped;
        }
        return Ok(MissedEnd::Capped);
    }

    // P: through T, square to the rail there (the round's section plane at T's station: on a
    // surface of revolution the rail's tangent is the centre line's)
    let normal = rail_curve
        .evaluate(k, t_t, 1, true, true)?
        .get(1)
        .copied()
        .ok_or_else(nul)?
        .unitize()?;
    let cap = cap_plane_through(k, target, faces, t_pt, normal)?;
    // Q on P: the side edge's crossing with P nearest its nearest approach
    let cap_domain = cap.natural_uv_domain_with_nurb(k)?;
    let on_cap = cap.global_curve_intersect(
        k,
        [CliffHandle::Curve(&side_curve), CliffHandle::Surface(&cap)],
        &cap_domain,
        &side_curve,
        &side_ivl,
        tol,
    )?;
    let mut q_on_p: Option<(f64, Point3)> = None;
    for sol in on_cap.as_slice() {
        let t = sol.start.param(0)?;
        let p = side_curve.evaluate_point(k, t)?;
        if q_on_p.is_none_or(|(_, best)| p.distance(q) < best.distance(q)) {
            q_on_p = Some((t, p));
        }
    }
    let Some((t_q, q)) = q_on_p else {
        return Ok(MissedEnd::NotTaken);
    };
    // E ∩ P from Q into the round, and D where it meets the round's surface
    let fillet_surface = pseudo
        .geom(geom)?
        .fillet_surface(None)?
        .ok_or_else(nul)?
        .clone();
    let e_surface = crate::topology::face::p2::surface(target, end_face)?
        .ok_or_else(nul)?
        .clone_for_evaluation()?;
    let e_domain = e_surface.natural_uv_domain_with_nurb(k)?;
    let on_e = e_surface.drop_point::<NoObject>(k, q, &e_domain, &DropPointOptions::default())?;
    if !on_e.success {
        return Ok(MissedEnd::NotTaken);
    }
    let n_e = e_surface.evaluate_normal(k, on_e.result_uv, Side::Left, Side::Left)?;
    let mut dir = n_e.cross(normal).unitize()?;
    let s_domain = fillet_surface.natural_uv_domain_with_nurb(k)?;
    let on_s =
        fillet_surface.drop_point::<NoObject>(k, q, &s_domain, &DropPointOptions::default())?;
    if !on_s.success {
        return Ok(MissedEnd::NotTaken);
    }
    let towards = fillet_surface.evaluate_point(k, on_s.result_uv)? - q;
    if dir.dot(towards) < 0.0 {
        dir = -dir;
    }
    let trace = srf_srf_intersection(
        k,
        Some(q),
        None,
        Some(&mut dir),
        None,
        &e_surface,
        &cap,
        tol,
        corner.tangency_tol_radians,
        SrfSrfOptions::default(),
    );
    let trace = match trace {
        Ok(curves) => curves.curve_3d,
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Err(_) => None,
    };
    let Some(trace) = trace else {
        return Ok(MissedEnd::NotTaken);
    };
    let hits = match intersect_curve_surface(k, &trace, &fillet_surface) {
        Ok(hits) => hits,
        Err(e) if e.is_unported_or_cancelled() => return Err(e),
        Err(_) => return Ok(MissedEnd::NotTaken),
    };
    let mut d_pt: Option<Point3> = None;
    for &p in &hits.points {
        if d_pt.is_none_or(|best| p.distance(q) < best.distance(q)) {
            d_pt = Some(p);
        }
    }
    let Some(d_pt) = d_pt else {
        return Ok(MissedEnd::NotTaken);
    };
    // the cap's depth (Q to D, how far the round dips under E's edge at the crest) within
    // the tolerance: the cap has no extent, and the rail ends at Q, the side edge's point
    // nearest it, with a tolerance that covers the gap between them (the cap's width, at
    // most the gap whose square is the tolerance's share of the round: the rail's end
    // moved by what the kernel's tolerances allow, not a face too thin to build)
    let depth = d_pt.distance(q);
    let width = q.distance(t_pt);
    if depth <= tol || width <= tol {
        // the rail's own radius: the offset of the solver's surface on its side
        let rail_index = pseudo.rail_index_of_vertex(geom, Some(miss_fv))?;
        let radius = solver
            .surface(rail_index)?
            .ok_or_else(nul)?
            .surface
            .offset_distance()
            .abs();
        return Ok(MissedEnd::Refused(EndRefusal {
            comment: describe_end_edge_grazing_rail(width, radius - width),
            fit: radius - width,
            edge: eu1::edge(target, fil_eu)?,
            reason: None,
            narrow_end_face: None,
        }));
    }

    // the corner remade: the rib A to D on E, the rib D to T on P, the cap's edges T to Q
    // on F and Q to D on E
    let old_rib = *corner.edges.first().ok_or_else(nul)?;
    let a_fv = edge::other_vertex(pseudo.brep(), old_rib, Some(miss_fv))?.ok_or_else(nul)?;
    pseudo.delete_wire_fillet_edge(k, old_rib)?;
    corner.edges.clear();
    set_vertex_point(pseudo.brep_mut(), miss_fv, t_pt)?;
    let record = pseudo.fillet_vertex_mut(miss_fv)?;
    record.set_point_class(PointClassType::Face, Some(EntityRef::Face(rail_face)));
    record.set_fillet_vertex_type(FilletVertexType::RailXExtendedEdgeuse);
    record.set_status(FilStatus::Processed);
    if facing.is_some() {
        corner.met_at = Some([t_pt, d_pt]);
    }
    let d_fv = new_corner_vertex(k, pseudo, corner_id)?;
    set_vertex_point(pseudo.brep_mut(), d_fv, d_pt)?;
    let record = pseudo.fillet_vertex_mut(d_fv)?;
    record.set_point_class(PointClassType::Face, Some(EntityRef::Face(end_face)));
    record.set_fillet_vertex_type(FilletVertexType::Precomputed);
    record.set_status(FilStatus::Processed);
    corner.vertices.push(d_fv);
    let rib_on = |pseudo: &mut FilletBrep,
                  from: VertexId,
                  to: VertexId,
                  face: Option<FaceId>|
     -> Result<EdgeId> {
        let rib = pseudo.make_fillet_edge(Some(from), Some(to), Some(corner_id))?;
        let fe = pseudo.fillet_edge_mut(rib)?;
        fe.set_fillet_edge_type(FilletEdgeType::FilletXSideFace);
        fe.set_original_face(face);
        let prim = eu1::primary_edgeuse(pseudo.brep(), rib)?.ok_or_else(nul)?;
        pseudo.set_edgeuse_fillet_geom(prim, Some(geom))?;
        Ok(rib)
    };
    let rib_e = rib_on(pseudo, a_fv, d_fv, Some(end_face))?;
    let rib_p = rib_on(pseudo, d_fv, miss_fv, None)?;
    corner.edges.push(rib_e);
    corner.edges.push(rib_p);
    // no cap where the blend of the End facing this one goes on from the rib on P
    if facing.is_none() {
        let q_fv = new_corner_vertex(k, pseudo, corner_id)?;
        set_vertex_point(pseudo.brep_mut(), q_fv, q)?;
        let record = pseudo.fillet_vertex_mut(q_fv)?;
        record.set_point_class(PointClassType::Edgeuse, Some(EntityRef::Edgeuse(side_eu)));
        record.set_original_t_param(t_q);
        record.set_fillet_vertex_type(FilletVertexType::Precomputed);
        record.set_status(FilStatus::Processed);
        corner.vertices.push(q_fv);
        for (from, to, face) in [(miss_fv, q_fv, rail_face), (q_fv, d_fv, end_face)] {
            let fe_id = pseudo.make_fillet_edge(Some(from), Some(to), Some(corner_id))?;
            let fe = pseudo.fillet_edge_mut(fe_id)?;
            fe.set_fillet_edge_type(FilletEdgeType::Precomputed);
            fe.set_original_face(Some(face));
            corner.edges.push(fe_id);
        }
    }
    // the rib on E, computed while the end face is still the corner's side face
    {
        let lookup = CornerLookup {
            this: Some((Some(corner_id), &*corner)),
            ..Default::default()
        };
        let context = SweptEdgeContext(solvers);
        pseudo.calc_fillet_int_side_face_with_context_and_error_info(
            k,
            rib_e,
            Some(corner_id),
            lookup,
            &context,
            target,
            None,
        )?;
    }
    corner.end_cap = Some(cap);
    if let Some(blend) = corner.blend.as_mut() {
        blend.end = if facing.is_some() {
            super::BlendEnd::Met
        } else {
            super::BlendEnd::Capped
        };
    }
    Ok(MissedEnd::Capped)
}

/// Not the fork's (#32020): that the End `id` of `corners`, which ends on the blend facing it
/// ([`super::BlendEnd::Met`]), does: another such End ends at the same two points, within the
/// corner's tolerance. The two search the same side edge for its nearest approach to their own
/// rails, one circle where the blends are revolved about one axis; where the rails are not one
/// curve, or one falls short of the other, a piece of the wall would stay between the blends.
///
/// # Errors
/// A stage failure where no End does.
pub fn blends_meet(corners: &[FilletCorner], id: FilletCornerId) -> Result<()> {
    let own = corners.get(id.0 as usize).ok_or_else(nul)?;
    let [rail_end, rib_end] = own.met_at.ok_or_else(nul)?;
    let met = corners.iter().enumerate().any(|(i, other)| {
        i != id.0 as usize
            && other.blend.is_some_and(super::BlendCorner::is_met_end)
            && other.met_at.is_some_and(|[rail, rib]| {
                rail.distance(rail_end) <= own.approx_tol_3d
                    && rib.distance(rib_end) <= own.approx_tol_3d
            })
    });
    if met {
        Ok(())
    } else {
        Err(unbuildable(OP, CornerStep::EndRailNotPastSideEdge))
    }
}

/// The fork's `SmBlendCorner::CreateEndPatchOfEnd`'s branch for an End at a smooth vertex
/// (41a39ec): its cap (a copy of the plane with its analytics) is the corner's surface,
/// and its face is made (`MakeFaceBrep`). Returns `false` where the face fails, for the
/// caller to note `SM_FILERR_VERTEX_PROBLEM` ([`SMOOTH_END_CAP_FAILED`]) and return
/// `SM_ERR`.
///
/// # Errors
/// `SM_ERR_NULL_POINTER` without cap; those of the copy.
pub fn create_end_cap_patch(
    corner: &mut FilletCorner,
    env: &mut CornerPatchEnv<'_, '_>,
) -> Result<bool> {
    let cap = corner
        .end_cap
        .as_ref()
        .ok_or_else(|| bad_input(OP, CornerInput::EventNotSet, None))?
        .copy_and_add_analytics(env.k)?;
    corner.surfaces.push(cap);
    // a capped End past its vertex has its rib on the end face first: the cap's loop
    // is the rest (the rib on the cap and the cap's two edges)
    let all = corner.edges.clone();
    if all.len() == 4 {
        corner.edges = all.iter().skip(1).copied().collect();
    }
    let made = corner.make_face_brep_with(env);
    corner.edges = all;
    match made {
        Ok(()) => Ok(true),
        Err(e) if e.is_unported_or_cancelled() => Err(e),
        Err(_) => Ok(false),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::surface::cone::p1::Cone;
    use crate::surface::plane::p1::Plane;
    use crate::surface::surface::Surface;

    /// A real rollover just past the face: the ball touches F's surface 1e-5 rad (3e-5)
    /// past its tangent edge T, more than F's zone (1e-5) past it, and the rail end the trace
    /// gives sits on T's near side, 2e-5 off F's surface (within the blend's approximation
    /// tolerance, 4e-5, which a foot taken to that tolerance would accept as on F). Solved on
    /// the faces, the rail end is the closed-form contact, past T, so it classifies off F.
    ///
    /// F: the cylinder of radius 3 about the z axis, trimmed at T, the line at 60 degrees;
    /// the ball (radius 1) touches it from inside, its centre at radius 2, and touches G, the
    /// plane x = a, from the side x < a: 2 cos(theta) = a - 1. The End's plane is z = 0.
    #[test]
    fn a_rail_end_rolled_just_past_its_face_is_solved_past_it() {
        let k = Kernel::default();
        let f = Surface::from(Cone::new_cylinder_bounded(
            Point3::new(0.0, 0.0, -10.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            3.0,
            0.0,
            360.0,
            20.0,
            false,
            false,
            false,
        ));
        let t = 60.0_f64.to_radians();
        let theta = t + 1e-5;
        let a = 2.0 * det::cos(theta) + 1.0;
        let g = Surface::from(Plane::from_normal(
            Point3::new(a, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
        ));
        let want = Point3::new(3.0 * det::cos(theta), 3.0 * det::sin(theta), 0.0);
        // the centre lies inside F: against F's normal where it points out
        let domain = f.natural_uv_domain_with_nurb(&k).unwrap();
        let foot = f
            .drop_point::<NoObject>(&k, want, &domain, &DropPointOptions::default())
            .unwrap();
        let n = f
            .evaluate_normal(&k, foot.result_uv, Side::Left, Side::Left)
            .unwrap();
        let f_offset = if n.dot(want) > 0.0 { -1.0 } else { 1.0 };
        // the trace's rail end: on T's near side, 2e-5 off F's surface
        let near = t - 0.5e-5;
        let start =
            Point3::new(3.0 * det::cos(near), 3.0 * det::sin(near), 0.0) * (1.0 + 2e-5 / 3.0);
        assert!(start.distance(want) < 4e-5 * 2.0);
        // a near miss: the rail end's foot on F lies inside T by more than F's zone, so a
        // foot taken at the rail's tolerance would call it on F
        let zone = 1e-5;
        let inside = 3.0 * (t - det::atan2(start.y, start.x));
        assert!(inside > zone, "{inside}");
        // the centre lies on G's negative side (x < a): G's signed offset is -1
        let solve = |g_offset: f64| {
            rail_end_on_surfaces(
                &k,
                &f,
                f_offset,
                &g,
                g_offset,
                Point3::new(0.0, 0.0, 0.0),
                Vec3::new(0.0, 0.0, 1.0),
                start,
                zone,
            )
            .unwrap()
        };
        let got = solve(-1.0).unwrap();
        assert!(got.distance(want) <= 1e-9, "{got:?} against {want:?}");
        // past T, by more than F's zone, along F
        let past = 3.0 * (det::atan2(got.y, got.x) - t);
        assert!(past > 2e-5, "{past}");
        // the offset is signed: a ball on G's other side (x > a) would need its centre at
        // radius 2 with x = a + 1 > 2, which no point of F gives, so nothing is solved
        assert_eq!(solve(1.0), None);
    }

    /// A circle of radius R meeting, at the angle `b` off tangent, the arc of radius `rho`
    /// continued, on the far side of it from the blend, and curving back across it (their
    /// centres on opposite sides): over the arc's tangent it stands `-tan(b) x` to first order
    /// and `x^2 / (2 R cos^3 b)` to second, the arc `-x^2 / (2 rho)`.
    fn circle_over_arc(big: f64, rho: f64, b: f64) -> (f64, f64) {
        (
            -det::tan(b),
            1.0 / (2.0 * big * det::powi(det::cos(b), 3)) + 1.0 / (2.0 * rho),
        )
    }

    #[test]
    fn a_curve_touches_a_line_and_bends_away_only_where_its_slope_is_within_the_tolerance() {
        let tol = 4e-5;
        // the rim of a post of radius 6 that touches the wall: 1 / 12 off per x^2, on its side
        let post = -1.0 / 12.0;
        assert!(touches_and_bends_away(0.0, post, 8.5, tol));
        // on the face's side, the face is the sliver
        assert!(!touches_and_bends_away(0.0, -post, 8.5, tol));
        // the post set into the wall by `depth` crosses it at the slope sqrt(4 depth / 12), and
        // set off from it by as much run on back would: the tolerance tells both from a touch
        for (depth, touches) in [(0.9 * tol, true), (1.1 * tol, false)] {
            let slope = (4.0 * depth / 12.0_f64).sqrt();
            for first in [slope, -slope] {
                assert_eq!(touches_and_bends_away(first, post, 8.5, tol), touches);
            }
        }
        // a flat wall that leaves at 5 degrees, on either side; and a lens a disc of radius 200
        // leaves on a 45 degree cut 5 degrees off its tangent, which bends back to the chord
        for first in [0.0875, -0.0875] {
            assert!(!touches_and_bends_away(first, 0.0, 34.0, tol));
        }
        assert!(!touches_and_bends_away(0.123, -0.0036, 34.9, tol));
        // off by less than the tolerance all along, and no number
        assert!(!touches_and_bends_away(0.0, -1e-9, 34.0, tol));
        for not in [f64::NAN, f64::INFINITY] {
            assert!(!touches_and_bends_away(not, post, 8.5, tol));
            assert!(!touches_and_bends_away(0.0, not, 8.5, tol));
        }
    }

    #[test]
    fn the_bend_takes_the_continuing_edge_under_the_edge_continued_until_it_turns_back() {
        // it turns back at x = 0.1 / (2 * 0.02) = 2.5, 0.1 * 2.5 - 0.02 * 2.5^2 deep
        assert!((depth_under_edge_continued(-0.1, 0.02, 40.0) - 0.125).abs() < 1e-15);
        // past the span's end: its depth there
        let at_end = 0.1 * 2.0 - 0.02 * 2.0 * 2.0;
        assert!((depth_under_edge_continued(-0.1, 0.02, 2.0) - at_end).abs() < 1e-15);
        // never: the bend's own share at the span's end, whatever the second order
        assert!((depth_under_edge_continued(-0.1, 0.0, 40.0) - 4.0).abs() < 1e-15);
        assert!((depth_under_edge_continued(-0.1, -0.02, 40.0) - 4.0).abs() < 1e-15);
        // circles of R 55 and R 49 meeting 6 degrees off tangent: first^2 / (4 second), which
        // is, to second order, how thick the two discs' overlap is: the radii less the
        // distance between the centres
        let b = 6.0_f64.to_radians();
        let (first, second) = circle_over_arc(55.0, 49.0, b);
        let depth = depth_under_edge_continued(first, second, 33.9);
        assert!((depth - first * first / (4.0 * second)).abs() < 1e-15);
        let apart = (55.0_f64 * 55.0 + 49.0 * 49.0 + 2.0 * 55.0 * 49.0 * det::cos(b)).sqrt();
        assert!((depth - (55.0 + 49.0 - apart)).abs() < 2e-4, "{depth}");
    }

    #[test]
    fn a_bend_towards_the_blend_or_none_takes_the_continuing_edge_nowhere_under() {
        for second in [-0.02, 0.0, 0.02] {
            assert_eq!(depth_under_edge_continued(0.0, second, 40.0), 0.0);
            assert_eq!(depth_under_edge_continued(0.1, second, 40.0), 0.0);
        }
        // an undefined slope decides nothing: no depth exceeds a tolerance
        let undefined = depth_under_edge_continued(f64::NAN, 0.02, 40.0);
        assert!(undefined.is_nan() || undefined == 0.0);
    }

    /// The bend whose depth is the tolerance, on the same circles: `tan(b) = 2 sqrt(second
    /// tol)` with `second` at that bend (two steps of the fixed point; it barely moves).
    /// Just inside it the depth is under the tolerance, just past it over.
    #[test]
    fn the_depth_crosses_the_tolerance_at_the_bend_that_reaches_it() {
        let tol = 1e-5;
        let mut b = 0.0_f64;
        for _ in 0..4 {
            let (_, second) = circle_over_arc(55.0, 49.0, b);
            b = det::atan(2.0 * (second * tol).sqrt());
        }
        // about 0.05 degrees
        assert!((b.to_degrees() - 0.0503).abs() < 1e-3, "{}", b.to_degrees());
        let depth = |b: f64| {
            let (first, second) = circle_over_arc(55.0, 49.0, b);
            depth_under_edge_continued(first, second, 33.9)
        };
        assert!(depth(b * (1.0 - 1e-6)) < tol);
        assert!(depth(b * (1.0 + 1e-6)) > tol);
    }

    /// Solvers that every lookup fails on with `err`: the roll-over tests below must decide
    /// without them, or fall back to main's refusal when a lookup fails.
    struct FailingSolvers(fn() -> SolidError);

    impl SweptSolvers for FailingSolvers {
        fn solver_of_edgeuse(&self, _: EdgeuseId) -> Result<&FilletSolver> {
            Err((self.0)())
        }
        fn offset_radii_can_change(&self, _: EdgeuseId) -> Result<bool> {
            Err((self.0)())
        }
        fn solver(&self, _: FilletSolverId) -> Result<&FilletSolver> {
            Err((self.0)())
        }
        fn constant_offsets(&self, _: FilletSolverId) -> Result<Option<[f64; 2]>> {
            Err((self.0)())
        }
    }

    /// `end_section_rolls_over` for the other rail's end `g_end` of `pseudo`, on an empty
    /// target with ids the test never reaches.
    fn rolls_over(
        pseudo: &FilletBrep,
        g_end: Option<VertexId>,
        solvers: &FailingSolvers,
    ) -> Result<bool> {
        let k = Kernel::default();
        let mut target = Brep::new();
        end_section_rolls_over(
            &k,
            &mut target,
            pseudo,
            solvers,
            EdgeuseId::from_index(0),
            FaceId::from_index(0),
            FaceId::from_index(1),
            g_end,
        )
    }

    /// A pseudo-B-rep with one fillet vertex of status `status`.
    fn pseudo_with_vertex(status: FilStatus) -> (FilletBrep, VertexId) {
        let k = Kernel::default();
        let mut pseudo = FilletBrep::new();
        let v = pseudo
            .brep_mut()
            .add_vertex_record(crate::topology::Vertex::default())
            .unwrap();
        let mut fv = crate::blend::fillet_geom::p1::FilletVertex::new(&k, None);
        fv.set_status(status);
        pseudo.insert_fillet_vertex(v, fv);
        (pseudo, v)
    }

    fn lookup_failed() -> SolidError {
        SolidError::blend(
            OP,
            BlendFailure::FilletSetUpInvalid(FilletSetUp::SolverExecutive),
        )
    }

    fn cancelled() -> SolidError {
        SolidError::Cancelled { operation: OP }
    }

    /// #20757's review: a rail end on G the solver has not solved yet proves no roll-over
    /// past the end face. `end_section_rolls_over` is then `false`, so `calc_end_edges`
    /// takes main's branch, `refuse_end_past_side_edge` (the refusal naming the radius at
    /// which the rail reaches its side edge's end), not `EndEdges::Built`. It decides before
    /// any solver lookup (every lookup here fails).
    #[test]
    fn an_unsolved_other_rail_end_proves_no_roll_over_and_keeps_main_s_refusal() {
        let (pseudo, g_end) = pseudo_with_vertex(FilStatus::Unprocessed);
        assert!(!rolls_over(&pseudo, Some(g_end), &FailingSolvers(lookup_failed)).unwrap());
    }

    /// #21099: a failure inside the roll-over test (here the solver lookup of a solved rail
    /// end, or a vertex the pseudo-B-rep does not know) proves nothing; the End is refused as
    /// on main, not ended in an error main never reached. Cancellation still propagates.
    #[test]
    fn a_failed_roll_over_test_keeps_main_s_refusal_but_passes_cancellation_on() {
        let (pseudo, g_end) = pseudo_with_vertex(FilStatus::Processed);
        assert!(!rolls_over(&pseudo, Some(g_end), &FailingSolvers(lookup_failed)).unwrap());
        assert!(!rolls_over(
            &pseudo,
            Some(VertexId::from_index(7)),
            &FailingSolvers(lookup_failed)
        )
        .unwrap());
        assert!(matches!(
            rolls_over(&pseudo, Some(g_end), &FailingSolvers(cancelled)),
            Err(SolidError::Cancelled { .. })
        ));
    }

    /// #20757's review (CodeRabbit): on a non-cliff End both rails can miss their side
    /// edges. The roll-over is proven for one miss only; the other rail's end lies past its
    /// own side edge, so the section through it proves nothing. `end_section_rolls_over` is
    /// then `false` before any lookup, and `calc_end_edges` refuses the End as before #20757
    /// (`refuse_end_past_side_edge`), not `EndEdges::Built`. The same solved rail end, not
    /// missed, does reach the section test (its cancelled lookup propagates).
    #[test]
    fn a_second_side_edge_miss_proves_no_roll_over_and_keeps_main_s_refusal() {
        let (pseudo, g_end) = pseudo_with_vertex(FilStatus::Processed);
        assert!(!rolls_over(&pseudo, None, &FailingSolvers(cancelled)).unwrap());
        assert!(matches!(
            rolls_over(&pseudo, Some(g_end), &FailingSolvers(cancelled)),
            Err(SolidError::Cancelled { .. })
        ));
    }

    /// The other rail's end `calc_end_edge_geom` hands `end_section_rolls_over`: the rail end
    /// that is not the miss, or `None` where it missed its side edge too, from either end.
    #[test]
    fn the_other_rail_end_is_none_where_it_missed_its_side_edge_too() {
        let start = VertexId::from_index(3);
        let end = VertexId::from_index(5);
        assert_eq!(other_rail_end(start, start, end, [true, true]), None);
        assert_eq!(other_rail_end(start, start, end, [true, false]), Some(end));
        assert_eq!(other_rail_end(end, start, end, [true, true]), None);
        assert_eq!(other_rail_end(end, start, end, [false, true]), Some(start));
    }

    /// SolidCraft #21938: a point on the fillet's other face G with a tiny positive
    /// floating-point distance to G (within G's zone tolerance) is reported as `on_g` with
    /// radius 0, not bisected down to `radius * 2^-41`.
    #[test]
    fn ball_touching_on_treats_a_point_within_other_face_zone_as_on_g() {
        use crate::blend::fillet_custom_solver::{OffsetSurface as SolverOffsetSurface, SurfaceId};
        use crate::blend::fillet_solver::p1::FilletSolver;
        use crate::topology::{Face, ShellId};

        let k = Kernel::default();
        let mut target = Brep::new();
        let g_surface = Surface::from(Plane::from_normal(
            Point3::new(3.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
        ));
        let mut g_face = Face::new(ShellId::from_index(0));
        g_face.surface = Some(g_surface);
        let other_face = target.add_face_record(g_face).unwrap();

        let f_surface = Surface::from(Cone::new_cylinder_bounded(
            Point3::new(0.0, 0.0, 0.0),
            Vec3::new(1.0, 0.0, 0.0),
            Vec3::new(0.0, 1.0, 0.0),
            5.0,
            0.0,
            360.0,
            30.0,
            false,
            false,
            false,
        ));
        let offset_f =
            SolverOffsetSurface::new(&k, -4.0, f_surface, SurfaceId::Free(1), 0).unwrap();
        let mut fs = FilletSolver::new(1.0e-5, 1.0e-4, 1.0e-4);
        fs.surfaces[0] = Some(OffsetSurfaceSlot {
            key: 1,
            surface: offset_f,
        });

        // A point on the cylinder shifted by 1e-15 off G (x = 3): within G's zone tolerance,
        // so `ball_touching_on` must report `on_g = true, rho = 0.0` rather than bisecting to
        // `4.0 * 2^-41`.
        let p_on_g = Point3::new(3.0 - 1.0e-15, 4.0, 0.0);
        let (on_g, _within, rho) =
            ball_touching_on(&k, &target, &fs, 0, other_face, p_on_g, None).unwrap();
        assert!(on_g, "expected on_g = true, got rho = {rho}");
        assert_eq!(rho, 0.0);

        // A point genuinely away from G on the cylinder's back (-5, 0, 0) solves to rho = 4.0
        // (centre (-1, 0, 0) is distance 4 from x = 3).
        let p_mid = Point3::new(-5.0, 0.0, 0.0);
        let (on_g_mid, within_mid, rho_mid) =
            ball_touching_on(&k, &target, &fs, 0, other_face, p_mid, Some(5.0)).unwrap();
        assert!(!on_g_mid);
        assert!(within_mid);
        assert!((rho_mid - 4.0).abs() < 1e-9, "got {rho_mid}");
    }
}
