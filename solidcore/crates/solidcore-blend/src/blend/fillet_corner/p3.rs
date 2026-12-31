//! Fillet corners, part 3: corner classification ([`FilletCorner::create`]), the corner
//! constructors, the corner patch builders (default, 3x2 mixed-convexity, Nx1 and Nx2)
//! and the Nx2 corner's topology adjustment. `AdjustTangentCorner` is the base class's
//! success at every corner: the Nx2 override (`AdjustTwoBlendTangentCorner`) went with
//! the fork's smlib#113 (34288e5), every blend corner event's is the base class's, and
//! every two-blend corner is a blend corner (#2400).
//!
//! Upstream: `source/SMLib/src/SmFilletCorner.cpp`, `source/SMLib/inc/SmFilletCorner.h`.
//!
//! | Rust                                               | Upstream                                              |
//! |----------------------------------------------------|-------------------------------------------------------|
//! | [`FilletCorner`], [`FilletCornerKind`], [`FilletCorner::new`] | `SmFilletCorner` members and constructor, the derived classes and their constructors (CO-PORTED from `blend.fillet_corner_p1` / `_p2`, see below) |
//! | [`FilletCorner::new`] with [`FilletCornerKind::ConcaveNByN`] | `SmFilletConcaveNxNCorner::SmFilletConcaveNxNCorner` |
//! | [`FilletCorner::new`] with [`FilletCornerKind::ConvexNByN`] | `SmFilletConvexNxNCorner::SmFilletConvexNxNCorner` |
//! | [`FilletCorner::new`] with [`FilletCornerKind::FourByThree`] | `SmFillet4x3Corner::SmFillet4x3Corner`        |
//! | [`FilletCorner::new`] with [`FilletCornerKind::Open`] | `SmFilletOpenCorner::SmFilletOpenCorner`           |
//! | [`FilletCorner::new`] with [`FilletCornerKind::Degenerate`] | `SmFilletDegenerateCorner::SmFilletDegenerateCorner` |
//! | [`FilletCorner::corner_type`], [`FilletCornerKind::name`] | `GetCornerType`, `GetName` (per derived class)   |
//! | [`FilletCorner::create`] | `SmFilletCorner::Create` (with the fork's knife-edge refusal of a two-edge corner, `e418750`, WR-665; not upstream, the refusal of a 3x2 mixed-convexity corner whose rails cross, WR-710) |
//! | [`FilletCorner::is_mitre`], [`FilletCorner::filleted_edgeuses`] | the fork's `SmFilletNx2Corner::IsMitre`, `GetFilletedEdgeuses` (`9ba2b12`, WR-634) |
//! | [`FilletCorner::create_with_solver_lookup`] | `Create` with borrowed executive solvers |
//! | [`FilletCorner::calc_corner_geom`]                 | `SmFilletCorner::CalcCornerGeom`                      |
//! | [`FilletCorner::create_corner_patch`]              | `CreateCornerPatch` (virtual: `SmFilletCorner`, `SmFillet3x2MixedConvexityCorner`, `SmFilletNx1Corner`, `SmFilletNx2Corner`) |
//! | [`FilletCorner::create_corner_patch_default_with`], [`CornerPatchEnv`], [`CornerSolverStore`] | `SmFilletCorner::CreateCornerPatch` on a caller's objects (the executive's members it reads) |
//! | [`FilletCorner::adjust_topology`]                  | `AdjustTopology` (virtual; `SmFilletNx2Corner::AdjustTopology` here) |
//! | [`FilletCorner::adjust_topology_nx2_with`], [`Nx2AdjustContext`] | `SmFilletNx2Corner::AdjustTopology` (against a live or legacy context) |
//! | [`FilletExecutiveData`]                            | the `SmFilletExecutive` members the corner code reads and writes (`m_vEdgeuseSolverMap`, `GetFilletSolverOfEdgeuse`; `m_vExtendedSurfacesMap` for unit `blend.fillet_corner_p1`; CO-PORTED from `blend.fillet_executive_p1`) |
//!
//! Deviations:
//! - **The fork's mitre gap patch** (WR-644, tangency-labs/smlib@2223108):
//!   `adjust_topology_nx2` builds the concave
//!   corner's topology for a mitre whose rails meet the side edge apart
//!   ([`FilletCorner::bevel_gap_patch`]), and the Nx2 corner patch then fills only the gap.
//! - **Object model.** The class hierarchy is one [`FilletCorner`] record with a
//!   [`FilletCornerKind`]; the virtual methods dispatch on the kind. The pseudo-B-rep
//!   members (`m_vVertices`, `m_vEdges`) are ids of the executive's [`FilletBrep`];
//!   `m_cpVertex`, `m_pSolverEUs` and `m_pAllEUs` are ids of the B-rep being filleted.
//!   The executive and the fillet solvers are passed explicitly: the executive's
//!   edge-use-to-solver map as [`FilletExecutiveData`] with a solver slice, or a
//!   lookup borrowing its actual solver bases. A corner's identity (`this`, stored by
//!   new fillet vertices and edges) is [`CornerEnv::corner`]. The context is [`Kernel`].
//! - **Constructors.** `SmFilletCorner(...)` (unit `blend.fillet_corner_p1`) and the
//!   constructors of the derived classes owned by `blend.fillet_corner_p2`
//!   (`SmFilletNx1Corner`, `SmFillet3x2MixedConvexityCorner`, `SmFilletNx2Corner`, `SmFilletNxNCorner`) only
//!   initialise members: they are CO-PORTED here as [`FilletCorner::new`] so
//!   [`FilletCorner::create`] can build every kind. `m_eStatus` (never initialised
//!   upstream) starts as [`FilStatus::Unprocessed`]; `SmFilletNx2Corner`'s `m_bG1Case`
//!   (set by its `MakeCornerTopology`) starts as `false`.
//! - **Callees.** `MakeFaceBrep`, `sm_TestG1Continuity`,
//!   `SmFilletNx1Corner::CheckNx1Degeneracy`, `CreateEndPatch` and `CalcCornerVertGeom`
//!   are [`crate::blend::fillet_corner::p1`]'s. `NoteFilletError`
//!   ([`FilletExecutiveData::error`]) is CO-PORTED from `blend.fillet_executive_p1`.
//!   The corner methods take the kernel through [`CornerEnv::k`]
//!   (mutable: `MakeFaceBrep`'s `SmBrep::MakeFaceWithCurves` needs it). `MakeAnalyticCornerSurface` and
//!   the `SmFilletConvexNxNCorner` overrides are
//!   [`crate::blend::fillet_corner::p2`]'s, `SmFilletEdge::MakeFilletEdge` is
//!   `FilletBrep::make_fillet_edge` and `ReCalcFilletGeom` is
//!   `FilletBrep::re_calc_fillet_geom` on the corner's solvers.
//! - **Face sides** (not upstream; WR-613, the fork's tangency-labs/smlib@7fd9fb0):
//!   `CreateCornerPatch` marks the ordered edges that have an original face and builds
//!   its patch with [`BSplineSurface::create_corner_blend_on_faces`], so the patch meets
//!   the body's faces along those edges (upstream's `CreateCornerBlend` has no marks).
//! - **Nx2 adjustments.** The replaced corner edge of the Nx2 topology adjustment is
//!   deleted from the pseudo B-rep (`FilletBrep::delete_fillet_edge`, upstream's
//!   `delete`).
//! - **Topology moves.** `SmVertex::Remove` / `PostInsert` of a vertex use (the
//!   `SmOwningTopology` list operations) are applied to the pseudo B-rep's records
//!   directly; `SmVertex::SetPoint`'s notification resets the vertex uses' cached gaps.
//! - **Undefined inputs.** Where upstream dereferences `NULL` (a missing edge use
//!   neighbour, solver, surface generator, curve or vertex use; `m_pAllEUs` unset) or
//!   reads past an array (`(*pSolverEUs)[0]` of an empty list, the three vertices of a
//!   three-sided patch), the port returns [`SolidError::InvalidInput`] or
//!   `SM_ERR_NULL_POINTER`; a classification object of the wrong kind where upstream
//!   casts blindly is [`SolidError::InvalidInput`]. `SmFilletNx2Corner::CreateCornerPatch`
//!   walks `m_vVertices` down from `GetSize() - 1` with an unsigned index: an empty list
//!   wraps around upstream and is [`SolidError::InvalidInput`] here.
//! - **Iteration.** The walk around the corner vertex in [`FilletCorner::create`]
//!   (next edge use = radial of the clockwise neighbour) is a permutation of the edge
//!   uses, so it returns to its start; it is bounded by the B-rep's edge use count (an
//!   error past it, which only corrupt topology reaches). There is no recursion.
//!
//! The Nx1 selector reads a failed binormal status as a degenerate corner (the fork,
//! tangency-labs/smlib 66b02de, keeps it).
//!

use std::collections::BTreeMap;

use crate::blend::blend_corner::{BlendCornerEvent, BlendEnd};
use crate::blend::edge_support::CURVE_TOL;
use crate::blend::fillet_corner::p1;
use crate::blend::fillet_corner::p2::find_concave_edgeuses;
use crate::blend::fillet_corner::topology::{
    check_tangential_edgeuse_at_parameter, corner_input, is_tangent_seam_at_vertex,
    no_original_face, set_up, shape_not_built,
};
use crate::blend::fillet_executive::p3::ErrorInfo;
use crate::blend::fillet_geom::p1::{
    FilStatus, FilletBrep, FilletCornerId, FilletCornerType, FilletEdgeType, FilletErrorType,
    FilletGeomId, FilletSolverId, FilletVertex, FilletVertexType,
};
use crate::blend::fillet_solver::p1::{FilletSolver, FilletSolverOps, FilletSurfaceGeneratorType};
use crate::blend::fillet_solver::p5::edge_bounds_material_linked;
pub use crate::blend::ids::FilletCornerKind;
use crate::curve::curve::{Curve, CurveKind};
use crate::error::blend::{BlendFailure, CornerInput, CornerPatchMiss, CornerShape, FilletSetUp};
use crate::error::{ignored, EntityRef, Failure, Result, SolidError, SM_ERR, SM_ERR_NULL_POINTER};
use crate::intersect::point_class::PointClassType;
use crate::kernel::Kernel;
use crate::math::{rad_to_deg, Point3, Vec3, BIG_DOUBLE};
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_surface::BSplineSurface;
use crate::nurbs::b_spline_surface_n_lib::p2::{BlendNeighbour, OrientType};
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::edgeuse::{p1 as eu1, p2 as eu2};
use crate::topology::{
    edge, vertex as vertex_of, Brep, EdgeId, EdgeuseId, FaceId, VertexId, VertexuseId,
};

const OP_CREATE: &str = "blend::fillet_corner::p3::create";
const OP_PATCH: &str = "blend::fillet_corner::p3::create_corner_patch";
const OP_3X2: &str = "blend::fillet_corner::p3::create_corner_patch_3x2";
const OP_NX2_PATCH: &str = "blend::fillet_corner::p3::create_corner_patch_nx2";
const OP_TOPO: &str = "blend::fillet_corner::p3::adjust_topology";
const OP_JOIN: &str = "blend::fillet_corner::p3::join_with";

/// `SM_BIG_DOUBLE`.
const SM_BIG_DOUBLE: f64 = BIG_DOUBLE;

// ---- co-ported records --------------------------------------------------------------

/// An object identity recorded in [`FilletExecutiveData::error`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ExecutiveErrorObject {
    /// A vertex of the B-rep being filleted (`m_cpVertex`).
    TargetVertex(VertexId),
    /// A fillet vertex of the pseudo B-rep (`SmFilletVertex*`).
    FilletVertex(VertexId),
    /// The fillet surface of a [`FilletGeomId`] (`pFilletGeom->GetFilletSurface()`).
    FilletGeomSurface(FilletGeomId),
    /// A target face's surface (`extended = false`) or registered extended surface
    /// (`extended = true`, `m_vExtendedSurfacesMap`).
    TargetFaceSurface {
        /// Target face id.
        face: FaceId,
        /// Whether the surface came from `extended_surfaces_map`.
        extended: bool,
    },
    /// The temporary planar end-face surface constructed by `CalcFilletIntSideFace`
    /// when `!corner.is_extended_surface_patch()`.
    TempEndPlane(EdgeId),
    /// The cap plane of an End at a smooth vertex (`GetEndCapSurface()`, the fork's
    /// 41a39ec), whose corner's end rib is this edge.
    EndCap(EdgeId),
}

/// The members of `SmFilletExecutive` read and written by the corner code (CO-PORTED from
/// `blend.fillet_executive_p1`).
#[derive(Debug, Clone, Default)]
pub struct FilletExecutiveData {
    /// `m_vEdgeuseSolverMap`: the fillet solver of each filleted edge use.
    pub edgeuse_solver_map: BTreeMap<EdgeuseId, FilletSolverId>,
    /// `m_vExtendedSurfacesMap`: the extended surface registered for a face of the
    /// original B-rep (`SmFilletCorner::AddExtendedOriginalSurface` /
    /// `GetExtendedSurface`, unit `blend.fillet_corner_p1`).
    pub extended_surfaces_map: BTreeMap<FaceId, Surface>,
    /// `m_bDoGlobalMerge` (read by `SmFilletCorner::CalcCornerEdgeGeom`).
    pub do_global_merge: bool,
    /// `m_vTopoEdges`: the fillet edges recorded for the topology insertion, in order
    /// (`None` keeps a null entry).
    pub topo_edges: Vec<Option<EdgeId>>,
    /// `m_sErrorInfo`: fillet error state recorded by `NoteFilletError` /
    /// `RecordFilletError`.
    pub error: ErrorInfo<ExecutiveErrorObject>,
    /// Corner arena indexed by [`FilletCornerId`] (`SmFilletCorner*` storage).
    pub corners: BTreeMap<FilletCornerId, FilletCorner>,
    /// `m_vFilletCorners`: ordered active corner ids in the executive.
    pub fillet_corners: Vec<FilletCornerId>,
    /// `m_vVertexCornerMap`: target B-rep vertex -> active corner id.
    pub vertex_corner_map: BTreeMap<VertexId, FilletCornerId>,
    /// `m_vFilletSolvers`: ordered active solver ids in the executive.
    pub fillet_solvers: Vec<FilletSolverId>,
    /// `m_vEarlierPassFaces` (the fork's, tangency-labs/smlib@9822462): the faces an
    /// earlier pass of the same blend made, for `EndAtSmoothVertex`.
    pub earlier_pass_faces: Vec<FaceId>,
    /// `m_pAttributeE->GetUsers()`: the fillet-B-rep edges carrying the executive's
    /// edge attribute (`SM_AI_ALL_FILLET_EDGES`), in the order they were added. The
    /// executive's constructor creates the attribute with no users; `CreateFilletBrep`
    /// adds it to every edge of the fillet B-rep.
    pub attribute_e_users: Vec<EdgeId>,
}

impl FilletExecutiveData {
    /// `SmFilletExecutive::GetFilletSolverOfEdgeuse`: the solver registered for `eu`,
    /// `None` when there is none.
    #[must_use]
    pub fn fillet_solver_of_edgeuse(&self, eu: EdgeuseId) -> Option<FilletSolverId> {
        self.edgeuse_solver_map.get(&eu).copied()
    }

    /// `SmFilletExecutive::RemoveFromTopoEdges` (CO-PORTED from
    /// `blend.fillet_executive_p1`): drops the first entry equal to `e`, if any.
    pub fn remove_from_topo_edges(&mut self, e: EdgeId) {
        if let Some(i) = self.topo_edges.iter().position(|&x| x == Some(e)) {
            self.topo_edges.remove(i);
        }
    }
}

/// A fillet corner (`SmFilletCorner` and its derived classes).
#[derive(Debug, Clone)]
#[allow(clippy::struct_excessive_bools)] // upstream's independent SmBoolean members
pub struct FilletCorner {
    /// The derived class.
    pub kind: FilletCornerKind,
    /// `m_cpVertex`: the vertex being filleted (B-rep being filleted).
    pub vertex: Option<VertexId>,
    /// `m_pSolverEUs`: the outward edge uses around the corner that are filleted.
    pub solver_eus: Option<Vec<EdgeuseId>>,
    /// `m_pAllEUs`: all outward edge uses around the corner.
    pub all_eus: Option<Vec<EdgeuseId>>,
    /// `m_vVertices`: the fillet vertices of the corner (pseudo B-rep).
    pub vertices: Vec<VertexId>,
    /// `m_vEdges`: the fillet edges around the corner (pseudo B-rep).
    pub edges: Vec<EdgeId>,
    /// `m_vSurfaces`: the surfaces built for the corner (`SM_FILLETSURF_TYPE` is
    /// `SmSurface`: an end patch copied with `CopyAndAddAnalytics` can be analytic).
    pub surfaces: Vec<Surface>,
    /// The fillet-B-rep faces `MakeFaceBrep` built on [`Self::surfaces`], in order
    /// (upstream the faces own the `m_vSurfaces` pointers, so the registered corner
    /// patch surfaces are those faces' surfaces).
    pub surface_faces: Vec<FaceId>,
    /// `m_bBevel`.
    pub bevel: bool,
    /// `m_bBlending`.
    pub blending: bool,
    /// `m_bChamfer`.
    pub chamfer: bool,
    /// `m_bDegenerate`.
    pub degenerate: bool,
    /// `m_bCalcAsConstRad`.
    pub calc_as_const_rad: bool,
    /// `m_bTopologyAdjusted`.
    pub topology_adjusted: bool,
    /// Not upstream (SolidCraft #41815): the blend runs on past the vertex up a steep end face
    /// ([`crate::blend::blend_corner::end::SteepEnds`]).
    pub runs_up: bool,
    /// `m_bBevelGapPatch` (the fork's, WR-644, tangency-labs/smlib@2223108; `FALSE` from
    /// the constructor): a bevel (mitre) whose rails meet the side edge at two places, the
    /// gap between them on the side face's continuation filled by a patch
    /// (`SmFilletNx2Corner::AdjustTopology`).
    pub bevel_gap_patch: bool,
    /// `m_bExtendedSurfacePatch`.
    pub extended_surface_patch: bool,
    /// `m_dSetBackDist`.
    pub set_back_dist: f64,
    /// `m_dEaseDist` (the fork's, tangency-labs/smlib `e74bbd3`, #1376): the length along
    /// each edge before the setback over which each round's cross-section eases, by a C2
    /// law, from its own to the curvature-continuous section (the `G2` blend curve at
    /// thirds), and the corner's rail-rail curves meet the rails curvature-continuously.
    /// `0.0` (the default) is none: the pinned behaviour.
    pub ease_dist: f64,
    /// `m_dThisApproxTol3d`.
    pub approx_tol_3d: f64,
    /// `m_dTangencyTolRadians`.
    pub tangency_tol_radians: f64,
    /// Not upstream (tangency-labs/solidcraft#43530): how far from the vertex the End on the face
    /// past a slight bend reaches beside that face's own edges; 0 elsewhere.
    pub(crate) bend_reach: f64,
    /// `m_eStatus` (not initialised upstream).
    pub status: FilStatus,
    /// `m_bG1Case` of `SmFilletNx2Corner`.
    pub g1_case: bool,
    /// `m_bMitre` of `SmFilletNx2Corner` (the fork's, WR-634, tangency-labs/smlib@9ba2b12;
    /// `FALSE` from the constructor): the two blends are mitred at the common face's
    /// concave corner (`MakeCornerTopology`'s bevel at a corner of mixed convexity). Read
    /// by [`Self::is_mitre`].
    pub mitre: bool,
    /// The fork's blend corner (`SmBlendCorner`, smlib#79 step 4b; WR-697): its event and
    /// turn where the corner is one, `None` for the pinned corners that remain (the closed
    /// Nx1 corner's angle case, the 3x2 mixed-convexity, 4x3 and N x N corners). A blend
    /// corner is built by the Nx2 port (see [`crate::blend::blend_corner`]).
    pub blend: Option<crate::blend::blend_corner::BlendCorner>,
    /// The fork's Swept turn's own members (`m_pSideEU`, `m_pTurnSurface` and its loop;
    /// WR-697): set by its topology on a blend corner that is a Swept turn.
    pub swept: Option<crate::blend::blend_corner::swept::SweptTurn>,
    /// The fork's Ball's own members (`m_pBallSurface` and its loop; smlib#79 step 4c,
    /// WR-697): set by its topology on a blend corner that is a Ball.
    pub ball: Option<crate::blend::blend_corner::ball::BallCorner>,
    /// The blend corner's chamfer event (WR-716, #2345): its
    /// corner type, exact points and, until the patch takes it, the facet's face; set
    /// with [`Self::blend`] on a 3x3 chamfer corner that is the event.
    pub chamfer_corner: Option<crate::blend::blend_corner::chamfer::ChamferCorner>,
    /// The chamfer event's mitre of both convexities: the fillet geometries whose surfaces
    /// end at a rail short of the mitre point, each with that point. Their surfaces are
    /// continued to hold it once the rails are trimmed, before the faces are made
    /// (`chamfer::continue_chamfer_surfaces`): the rails' trim reads them at the ends of
    /// the surface's own parameter box.
    pub chamfer_reach: Vec<(FilletGeomId, Point3)>,
    /// The fork's Setback's own members (`m_vSetBacks`, `m_lFillOrder`, `m_bConvexSetBack`,
    /// `m_bSetBackOverflows`, `m_pFill`; smlib#104, WR-697): set at its creation on a blend
    /// corner that is a Setback.
    pub setback: Option<crate::blend::blend_corner::setback::SetbackCorner>,
    /// The fork's Mixed corner's own members (its ring and blends' solvers, and its two
    /// faces' surfaces and loops; smlib#82, WR-697): set by its topology on a blend corner
    /// that is a Mixed one.
    pub mixed: Option<crate::blend::blend_corner::mixed::MixedCorner>,
    /// Not the fork's (#19089): the support change's own members (its ring, its balls and,
    /// until the patches take them, its two faces): set at its creation on a blend corner
    /// that is one.
    pub support_ball: Option<crate::blend::blend_corner::support_ball::SupportBall>,
    /// Not the fork's (#17346 / solidcore#2546): a tight-corner Join's shared bridge geometry
    /// and side (`0` or `1`), set at corner classification once geometric room is proved.
    pub tight_corner: Option<crate::blend::blend_corner::tight_corner::TightCornerJoin>,
    /// The fork's `m_pEndCap` (smlib 41a39ec, WR-697): an End at a smooth vertex's plane
    /// square to its edge there (`GetEndCapSurface`), set by its topology.
    pub end_cap: Option<Surface>,
    /// Not upstream: the End of a chamfer that runs on past its edge's tangent end into the
    /// earlier chamfer's face there
    /// ([`crate::blend::fillet_corner::topology::nx1_end::RunsIntoEndFace`]), placed once
    /// the rails' ends are.
    pub runs_into_end_face: Option<crate::blend::fillet_corner::topology::nx1_end::RunsIntoEndFace>,
    /// Not upstream (#32020): where this End's blend ends on the blend of the End facing it
    /// ([`BlendEnd::Met`]): the rail's end and the end of the rib on the end face. The facing
    /// End's are the same two points ([`blends_meet`](crate::blend::blend_corner::end::blends_meet)).
    pub met_at: Option<[Point3; 2]>,
    /// Not upstream: the refusal for its size this End would have had, were its round not
    /// carried on to the one facing it: the executive holds it
    /// ([`HeldEnd`](crate::blend::fillet_executive::p3::HeldEnd)) until the blend is built.
    pub(crate) refusal_carried_past: Option<crate::blend::blend_corner::end::EndRefusal>,
    /// Not upstream (solidcore-native): for each rail of an Nx1 end that ends inside the face
    /// it rolled onto ([`crate::blend::fillet_corner::topology::nx1_end::TurnedBack`]), the cap
    /// edge along the foot edge's continuation there (an `SM_FE_ON_EXTEND_EDGE` fillet edge).
    /// Such a cap has an edge for each piece, four or five in all
    /// ([`FilletCorner::turned_back_cap`]).
    pub(crate) turned_back_arcs: [Option<EdgeId>; 2],
    /// Not upstream (#33644): the pieces of an Nx1 end's rib between a rail's end and the point
    /// where the round passes the side edge's far vertex, where the end face stops
    /// ([`PastEnd::short`](crate::blend::fillet_corner::topology::nx1_end::PastEnd)). The round
    /// meets the face beyond that vertex there: they bound the round's face, not the cap, so
    /// they are not among [`FilletCorner::edges`].
    pub(crate) foot_ribs: Vec<EdgeId>,
    /// Not upstream (#33644): for each of `foot_ribs`, the body's vertex where the end face stops
    /// and the rail's end. The body's own edge between them bounds what the blend takes off: the
    /// round's edge there is joined to it only by the last stitch.
    pub(crate) foot_ends: Vec<(VertexId, Point3)>,
    /// The cap follows this boundary of the continued end face, up to the rail crossing.
    pub(crate) continued_foot: Option<Box<(EdgeId, Curve)>>,
    /// Not upstream (#10876): the corner is made by the second pass of the blend corner's
    /// Roll-over ([`crate::blend::blend_corner::rollover`]), the concave chain's: a rail end
    /// is looked for across the cliff's tangent seam as well. Set only on the second pass's corner
    /// at V, where the concave chain meets the cliff.
    pub roll_over: bool,
    /// Not upstream (tangency-labs/solidcraft#34108): an Nx1 End at this corner whose two side
    /// edges lie on two faces meeting at the vertex along a straight notch edge is built split
    /// along the notch's line, each part of its cap on its own face
    /// ([`crate::blend::fillet_corner::topology::nx1_end`]'s `notch_split`). Set from the
    /// session's [`FilletSession::set_split_ends_at_notches`](crate::blend::fillet_executive::session::FilletSession::set_split_ends_at_notches).
    pub(crate) split_at_notch: bool,
    /// Not the fork's (tangency-labs/solidcraft#21940): a Join whose side seam on this face ends
    /// inside the band the round takes off (`join::seams_short_of_rails`): the rails never cross
    /// the seam, so the section's foot on this face keeps its name in the face's natural domain,
    /// and the blend's rail ends on it are not renamed to the trim curve's side of the seam.
    pub seam_short_of_rails: Option<FaceId>,
    /// Not upstream (#10876): the Roll-over's End across the cliff's tangent seam
    /// ([`crate::blend::blend_corner::rollover::seam_end`]), set by its topology: the end rib is
    /// two fillet edges, on the end face and on the wall, meeting at the seam, and the cap is
    /// two faces, one on each, split along the seam's line ([`FilletCorner::wide_cap`]).
    /// Also a round's End whose end face runs on smoothly into the next face before the rail
    /// ends (`fillet_corner::topology::nx1_end::run_on`).
    pub(crate) seam_cap: Option<SeamCap>,
    /// Not upstream (#17605): the face of the target an Nx1 End ends on, set by its topology
    /// (`finish_nx1_end`). The executive's extended surfaces are shared by all its corners, so
    /// a face having one does not make it this corner's end face.
    pub(crate) end_face: Option<FaceId>,
    /// Not upstream: how this End's end face was continued by its topology, before its rails
    /// were traced
    /// ([`reach_rail_ends`](crate::blend::fillet_corner::topology::nx1_end::reach::reach_rail_ends)).
    pub(crate) end_extension:
        Option<crate::blend::fillet_corner::topology::nx1_end::reach::EndExtension>,
    /// Not upstream: the ring of the Mitre turn that ends on the end face between its side
    /// edges ([`crate::blend::blend_corner::end_face_mitre`]), set by its topology on the
    /// blend corner that is one (two blended edges next to each other round a vertex of
    /// four). The later steps know the corner by it.
    pub(crate) end_face_mitre: Option<crate::blend::blend_corner::end_face_mitre::EndFaceMitre>,
    /// Not upstream (#16654, #31207): the Turn of two blends that both shrink to the vertex, their
    /// faces tangent there, so on each side their rails meet at the vertex itself and the mitre
    /// has no length. Each side may be one face or several the blends' faces run on into
    /// smoothly (a periodic face's seam, one surface split in pieces). Set at classification.
    pub(crate) pinch: bool,
    /// Not upstream (#14073): the angle (degrees) within which this two-blend corner's
    /// classification took a side edge's faces as tangent at the vertex (`classify`'s
    /// `join_tol_deg`: their sections stand within the B-rep's intersection tolerance).
    /// 0 where no two-blend classification ran: no side edge is tangent then.
    pub(crate) join_tol_deg: f64,
}

/// Not upstream (#10876): an Nx1 End whose rib and cap span the end face and the wall across
/// the cliff's tangent seam ([`FilletCorner::seam_cap`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct SeamCap {
    /// The fillet vertex S where the rib crosses the seam's line (placed by the topology).
    pub split_vertex: VertexId,
    /// The corner's rail end that is not the tangent end (on the wall's rim).
    pub rail_vertex: VertexId,
    /// The end face, the cap piece at the tangent end lies on (its extension).
    pub end_face: FaceId,
    /// The wall, the cap piece at the rail end lies on (its extension).
    pub wall: FaceId,
    /// W, where the seam meets the cap's side edge: the caps' other common point.
    pub seam_point: Point3,
}

/// What the corner methods operate on besides the corner itself.
#[derive(Debug)]
pub struct CornerEnv<'a> {
    /// `m_crContext`.
    pub k: &'a mut Kernel,
    /// The B-rep being filleted (`m_cpVertex`, the edge uses, original faces).
    pub target: &'a mut Brep,
    /// `m_pPseudoBrep`.
    pub pseudo: &'a mut FilletBrep,
    /// `m_pExecutive`'s members the corner methods read and write.
    pub exec: &'a mut FilletExecutiveData,
    /// The corner's identity (`this`, as new fillet vertices and edges store it).
    pub corner: Option<FilletCornerId>,
    /// The fillet solvers the geometries' `GetFilletSolver()` ids index (`id.0`).
    pub solvers: &'a mut [FilletSolver],
    /// `m_pExecutive->m_pFilletBrep`, the B-rep `MakeFaceBrep` builds the corner's faces
    /// in (`None`: `NULL`).
    pub fillet: Option<CornerFilletBrep<'a>>,
}

/// The solver store the corner-patch builders resolve fillet geometries' solvers
/// through (`pFilletGeom->GetFilletSolver()`, indexed by `FilletSolverId.0`).
pub trait CornerSolverStore {
    /// The solver at `index`, or `None` when it is not in the store.
    fn get(&self, index: usize) -> Option<&FilletSolver>;
    /// The number of solver slots (the identity a temporary solver takes).
    fn len(&self) -> usize;
    /// `GetSolverType` (virtual upstream) of the solver at `index`, or `None` when it is
    /// not in the store. A plain table has only the bases; a live session answers for its
    /// concrete solvers.
    ///
    /// # Errors
    /// Those of [`FilletSolverOps::solver_type`].
    fn solver_type(
        &self,
        index: usize,
    ) -> Option<Result<crate::blend::fillet_solver::p1::FilletSolverType>> {
        self.get(index).map(FilletSolverOps::solver_type)
    }
    /// Whether the store has no slots.
    fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// A plain solver table as a [`CornerSolverStore`].
#[derive(Debug, Clone, Copy)]
pub struct IndexedSolvers<'s>(pub &'s [FilletSolver]);

impl CornerSolverStore for IndexedSolvers<'_> {
    fn get(&self, index: usize) -> Option<&FilletSolver> {
        self.0.get(index)
    }
    fn len(&self) -> usize {
        self.0.len()
    }
}

/// What the corner-patch builders (`CreateCornerPatch`, `MakeAnalyticCornerSurface`,
/// `MakeFaceBrep` and their helpers) operate on besides the corner itself: the
/// legacy [`CornerEnv`] ([`CornerEnv::with_patch_env`]) or a live executive session.
pub struct CornerPatchEnv<'e, 'a> {
    /// `m_crContext`.
    pub k: &'e mut Kernel,
    /// The B-rep being filleted.
    pub target: &'e Brep,
    /// `m_pPseudoBrep`.
    pub pseudo: &'e mut FilletBrep,
    /// The executive's solvers.
    pub solvers: &'e dyn CornerSolverStore,
    /// `m_pExecutive->m_pFilletBrep` (`None`: `NULL`).
    pub fillet: Option<&'e mut CornerFilletBrep<'a>>,
    /// `FILEXEC_CORNER_ERR(this, "Corner Face Creation Error")`: notes the failed
    /// corner face on the executive.
    pub note_face_error: &'e mut dyn FnMut(&FilletCorner),
}

impl std::fmt::Debug for CornerPatchEnv<'_, '_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CornerPatchEnv")
            .field("target", &self.target)
            .field("pseudo", &self.pseudo)
            .field("fillet", &self.fillet)
            .finish_non_exhaustive()
    }
}

impl CornerEnv<'_> {
    /// Run `f` on this environment's corner-patch view (its executive's error notes
    /// the failed corner face).
    ///
    /// # Errors
    /// Those of `f`.
    pub fn with_patch_env<T>(
        &mut self,
        f: impl FnOnce(&mut CornerPatchEnv<'_, '_>) -> Result<T>,
    ) -> Result<T> {
        let CornerEnv {
            k,
            target,
            pseudo,
            exec,
            solvers,
            fillet,
            ..
        } = self;
        let mut note = |corner: &FilletCorner| {
            exec.error.note_corner_error(
                FilletErrorType::VertexProblem,
                corner.corner_type(),
                FilStatus::Failure,
                Some(corner.kind.name()),
                corner
                    .filleted_vertex()
                    .map(ExecutiveErrorObject::TargetVertex),
                [None, None], // For now, we don't generally have just two surfaces.
                [None, None], // For now, we don't generally have just two edgeuses.
                Some("Fillet Corner Error: Corner Face Creation Error"),
            );
        };
        let store = IndexedSolvers(solvers);
        let mut env = CornerPatchEnv {
            k,
            target,
            pseudo,
            solvers: &store,
            fillet: fillet.as_mut(),
            note_face_error: &mut note,
        };
        f(&mut env)
    }
}

/// The fillet B-rep of [`CornerEnv::fillet`] and the notification environment of its
/// entities (the face makers notify the new faces, edges and edge uses).
#[derive(Debug)]
pub struct CornerFilletBrep<'a> {
    /// The B-rep (`m_pFilletBrep`).
    pub brep: &'a mut Brep,
    /// The notification environment of `brep`'s entities.
    pub notify: edge::NotifyEnv<'a>,
}

/// What `SmFilletNx2Corner::AdjustTopology` reaches besides the corner itself.
pub trait Nx2AdjustContext {
    /// The kernel, the target B-rep, the pseudo-B-rep and the corner's identity.
    fn parts(&mut self) -> (&Kernel, &mut Brep, &mut FilletBrep, Option<FilletCornerId>);
    /// `SmFilletNx2Corner::AdjustConcaveCornerTopology` on `corner`.
    ///
    /// # Errors
    /// Those of the concave adjustment.
    fn adjust_concave_corner_topology(&mut self, corner: &mut FilletCorner) -> Result<()>;
}

impl Nx2AdjustContext for CornerEnv<'_> {
    fn parts(&mut self) -> (&Kernel, &mut Brep, &mut FilletBrep, Option<FilletCornerId>) {
        (&*self.k, &mut *self.target, &mut *self.pseudo, self.corner)
    }
    fn adjust_concave_corner_topology(&mut self, corner: &mut FilletCorner) -> Result<()> {
        corner.adjust_concave_corner_topology(self)
    }
}

fn invalid(op: &'static str, reason: &'static str) -> SolidError {
    SolidError::invalid_input(op, reason)
}

/// `SmVertex::SetPoint` on a pseudo-B-rep vertex: the notification resets the cached
/// gaps of every vertex use, then the point is stored.
pub(super) fn set_vertex_point(pseudo: &mut FilletBrep, v: VertexId, point: Point3) -> Result<()> {
    let brep = pseudo.brep_mut();
    for vu in brep.vertex(v)?.vertexuses.clone() {
        let rec = brep.vertexuse_mut(vu)?;
        rec.vertex_edge_gap.reset();
        rec.vertex_face_gap.reset();
    }
    brep.vertex_mut(v)?.point = point;
    Ok(())
}

/// `pFrom->Remove(pVU); pTo->PostInsert(pVU)` for a vertex use of the pseudo B-rep.
pub(crate) fn move_vertexuse(
    pseudo: &mut FilletBrep,
    vu: VertexuseId,
    from: VertexId,
    to: VertexId,
) -> Result<()> {
    let brep = pseudo.brep_mut();
    brep.vertex_mut(from)?.vertexuses.retain(|&x| x != vu);
    brep.vertexuse_mut(vu)?.vertex = Some(to);
    brep.vertex_mut(to)?.vertexuses.push(vu);
    Ok(())
}

/// The `SmBSplineCurve` part of a curve (`SM_CAST_PTR(SmBSplineCurve, ...)`: the
/// analytic curves derive from it upstream).
fn bspline_part(curve: &Curve) -> Option<BSplineCurve> {
    match curve.kind() {
        CurveKind::BSpline(c) => Some(c.clone()),
        CurveKind::Line(c) => Some(c.base.clone()),
        CurveKind::Ellipse(c) => Some(c.base().clone()),
        CurveKind::Hyperbola(c) => Some(c.base().clone()),
        CurveKind::Parabola(c) => Some(c.base().clone()),
        _ => None,
    }
}

/// The primary edge use of a pseudo-B-rep edge (`GetPrimaryEdgeuse`), required: a fillet
/// edge without one is invalid input ([`FilletSetUp::PrimaryEdgeUse`] at the edge,
/// `SM_ERR_NULL_POINTER`), as a caller can give the corner steps such an edge
/// (`FilletBrep::new`, a pub `FilletCorner::edges`).
pub(super) fn primary_eu(pseudo: &FilletBrep, e: EdgeId, op: &'static str) -> Result<EdgeuseId> {
    eu1::primary_edgeuse(pseudo.brep(), e)?.ok_or_else(|| {
        set_up(
            op,
            FilletSetUp::PrimaryEdgeUse,
            Some(EntityRef::Edge(e)),
            SM_ERR_NULL_POINTER,
        )
    })
}

/// A miss of the corner's patch step at `op` ([`BlendFailure::CornerPatchNotMade`]), with
/// the miss's status.
#[track_caller]
fn patch_miss(op: &'static str, miss: CornerPatchMiss) -> SolidError {
    SolidError::blend(op, BlendFailure::CornerPatchNotMade(miss))
}

/// A fillet edge's primary edge use `eu` without its mate
/// ([`FilletSetUp::PrimaryEdgeUseMate`], `SM_ERR_NULL_POINTER`).
fn no_mate(op: &'static str, eu: EdgeuseId) -> SolidError {
    set_up(
        op,
        FilletSetUp::PrimaryEdgeUseMate,
        Some(EntityRef::Edgeuse(eu)),
        SM_ERR_NULL_POINTER,
    )
}

/// The largest offset of `solver`'s surfaces: how far its section's centre (a round's ball
/// centre, the corner of a chamfer's offset planes) stands off each face, a round's radius
/// and a chamfer's `(d' - d cos w) / sin w` off the face with setback `d` (`d'` on the other,
/// wedge angle `w`), not its setbacks. #16627: the centre lies on its side face's offset at
/// this distance, so where the side faces meet at an angle `a` the shared section of a Join
/// stands at most `2 size tan(a / 2)` off the blends
/// (`blend_corner::join_within_xsect_tolerance_deg` derives it). `0` where it has no offset
/// surface yet.
///
/// # Errors
///
/// Those of [`FilletSolver::surface`].
fn round_size(solver: &FilletSolver) -> Result<f64> {
    let mut size = 0.0_f64;
    for rail in 0..2 {
        if let Some(slot) = solver.surface(rail)? {
            size = size.max(slot.surface.offset_distance().abs());
        }
    }
    Ok(size)
}

impl FilletCorner {
    /// Not upstream (solidcore-native): whether this Nx1 end's cap runs along a foot edge's
    /// continuation inside the face a rail rolled onto ([`FilletCorner::turned_back_arcs`]).
    #[must_use]
    pub(crate) fn turned_back_cap(&self) -> bool {
        self.turned_back_arcs.iter().any(Option::is_some)
    }

    /// Not upstream: an Nx1 cap of more than three edges, built as an end patch: a
    /// turned-back cap ([`FilletCorner::turned_back_cap`]) or a cap across the cliff's tangent
    /// seam ([`FilletCorner::seam_cap`], four edges, two faces), or an end whose
    /// cap boundary is split where its rolled support changes across a G1 seam.
    pub(crate) fn wide_cap(&self) -> bool {
        self.turned_back_cap()
            || self.seam_cap.is_some()
            || (self.is_end_on_end_face() && self.edges.len() > 3)
    }

    /// A seam cap or a wide end cap requires its end patch. If the end surface
    /// failed the extension check, the three-sided default patch cannot replace it.
    /// Refuse before either entrypoint can return success with no cap geometry.
    fn cap_needs_its_end_patch(&self) -> Result<()> {
        if !self.extended_surface_patch {
            let shape = if self.seam_cap.is_some() {
                Some(CornerShape::SeamCapEndFaceNotExtended)
            } else if self.wide_cap() || !self.foot_ribs.is_empty() {
                // (a turned-back cap that stops where the foot edge starts has three edges)
                Some(CornerShape::WideCapEndFaceNotExtended)
            } else {
                None
            };
            if let Some(shape) = shape {
                return Err(shape_not_built(OP_PATCH, shape));
            }
        }
        Ok(())
    }

    /// `SmFilletCorner(crContext, cpVertex, pSolverEUs, pAllEUs, pExec, dApproxTol3d,
    /// dTangencyTolRadians)` and the derived constructors (CO-PORTED, module docs):
    /// no fillet vertices, edges or surfaces, every flag off except
    /// `m_bExtendedSurfacePatch`, no setback; the degenerate corner sets
    /// `m_bDegenerate`; `m_bG1Case` starts `FALSE`. The closed Nx1 corner is not built:
    /// a closed edge meeting itself is the blend corner's Join or closed Turn (#2349).
    #[must_use]
    pub fn new(
        kind: FilletCornerKind,
        vertex: Option<VertexId>,
        solver_eus: Option<Vec<EdgeuseId>>,
        all_eus: Option<Vec<EdgeuseId>>,
        approx_tol_3d: f64,
        tangency_tol_radians: f64,
    ) -> Self {
        Self {
            kind,
            vertex,
            solver_eus,
            all_eus,
            vertices: Vec::new(),
            edges: Vec::new(),
            surfaces: Vec::new(),
            surface_faces: Vec::new(),
            bevel: false,
            blending: false,
            chamfer: false,
            // SmFilletDegenerateCorner: m_bDegenerate = TRUE
            degenerate: kind == FilletCornerKind::Degenerate,
            calc_as_const_rad: false,
            topology_adjusted: false,
            runs_up: false,
            bevel_gap_patch: false,
            extended_surface_patch: true,
            set_back_dist: 0.0,
            ease_dist: 0.0,
            approx_tol_3d,
            tangency_tol_radians,
            bend_reach: 0.0,
            status: FilStatus::Unprocessed,
            // SmFilletNx2Corner: m_bG1Case = FALSE until MakeCornerTopology
            g1_case: false,
            // SmFilletNx2Corner: m_bMitre = FALSE (the fork's, 9ba2b12)
            mitre: false,
            blend: None,
            swept: None,
            ball: None,
            chamfer_corner: None,
            chamfer_reach: Vec::new(),
            setback: None,
            mixed: None,
            support_ball: None,
            tight_corner: None,
            end_cap: None,
            runs_into_end_face: None,
            met_at: None,
            refusal_carried_past: None,
            turned_back_arcs: [None, None],
            foot_ribs: Vec::new(),
            foot_ends: Vec::new(),
            continued_foot: None,
            roll_over: false,
            split_at_notch: false,
            seam_short_of_rails: None,
            seam_cap: None,
            end_face: None,
            end_extension: None,
            end_face_mitre: None,
            pinch: false,
            join_tol_deg: 0.0,
        }
    }

    /// `SmFilletNx2Corner::IsMitre` (the fork's, WR-634, tangency-labs/smlib@9ba2b12):
    /// whether the two blends are mitred at the common face's concave corner.
    #[must_use]
    pub const fn is_mitre(&self) -> bool {
        self.mitre
    }

    /// `SmFilletNx2Corner::GetFilletedEdgeuses` (the fork's, WR-634,
    /// tangency-labs/smlib@9ba2b12): the corner's two filleted edge uses, outward from its
    /// vertex.
    ///
    /// # Errors
    ///
    /// Invalid input ([`BlendFailure::CornerInputInvalid`], at the corner's vertex): a
    /// caller builds the corner ([`FilletCorner::new`] takes its solver edge uses), so
    /// [`CornerInput::FilletedEdgeUsesNotGiven`] (`SM_ERR_NULL_POINTER`) without solver edge
    /// uses and [`CornerInput::FilletedEdgeUsesNotTwo`] (`SM_ERR`) unless there are exactly
    /// two.
    pub fn filleted_edgeuses(&self) -> Result<(EdgeuseId, EdgeuseId)> {
        const OP: &str = "blend::fillet_corner::p3::filleted_edgeuses";
        let at = self.vertex.map(EntityRef::Vertex);
        let kind = self.kind;
        let eus = self.solver_eus.as_ref().ok_or_else(|| {
            corner_input(
                OP,
                CornerInput::FilletedEdgeUsesNotGiven { kind },
                at,
                SM_ERR_NULL_POINTER,
            )
        })?;
        match eus.as_slice() {
            [first, second] => Ok((*first, *second)),
            _ => Err(corner_input(
                OP,
                CornerInput::FilletedEdgeUsesNotTwo {
                    kind,
                    given: eus.len(),
                },
                at,
                SM_ERR,
            )),
        }
    }

    /// `IsClosedJoin()` (virtual; the fork's 543d25a, WR-697): a blend corner's Join of
    /// one closed blended edge meeting itself. `FALSE` for every pinned corner.
    #[must_use]
    pub fn is_closed_join(&self) -> bool {
        self.blend
            .is_some_and(|blend| blend.is_closed_join(self.solver_eus.as_deref()))
    }

    /// Not the fork's (#2349): a blend corner's Turn of one closed blended edge meeting
    /// itself at an angle, Mitred ([`BlendCorner::is_closed_turn`]).
    ///
    /// [`BlendCorner::is_closed_turn`]: crate::blend::blend_corner::BlendCorner::is_closed_turn
    #[must_use]
    pub fn is_closed_turn(&self) -> bool {
        self.blend
            .is_some_and(|blend| blend.is_closed_turn(self.solver_eus.as_deref()))
    }

    /// One closed blended edge meeting itself: a closed Join or a closed Turn. Its blend
    /// is split in two at the corner, and the corner's edges hold both ends of it (where
    /// upstream tests `SM_FCR_N_x_1_CLOSED`, the fork its 1x1 corner's replacement,
    /// `IsClosedJoin`).
    #[must_use]
    pub fn meets_itself(&self) -> bool {
        self.is_closed_join() || self.is_closed_turn()
    }

    /// `IsEndOnEndFace()` (virtual; the fork's 53c47b8, WR-697): a blend corner's End on
    /// its end face(s). The fork asks it where pinned SMLib tests `SM_FCR_N_x_1`, so it
    /// holds for the pinned Nx1 corner too (the End on its end face is built by that
    /// corner's moved code, of its kind).
    #[must_use]
    pub fn is_end_on_end_face(&self) -> bool {
        match self.blend {
            Some(blend) => blend.is_end_on_end_face(),
            None => self.kind == FilletCornerKind::NByOne,
        }
    }

    /// `GetCornerType()`.
    #[must_use]
    pub const fn corner_type(&self) -> FilletCornerType {
        // the fork's SmBlendCorner::GetCornerType is SM_FCR_BLEND, which took over every
        // test of SM_FCR_N_x_2 one for one (74e9beb); the blend corner of any event is an
        // Nx2 corner by type here (WR-697). Not the chamfer event (WR-716, not the fork's):
        // it is closed by the convex NxN corner's topology, whose type it keeps, so the
        // executive's Nx2-only steps (the short rail squeeze, the Nx2 edge connectivity, a
        // mitred Turn's corner edges) do not take it for two blends meeting
        match self.blend {
            Some(blend) if !matches!(blend.event, BlendCornerEvent::Chamfer) => {
                FilletCornerType::NByTwo
            }
            _ => self.kind.corner_type(),
        }
    }

    // ---- SmFilletCorner::Create ------------------------------------------------------

    /// `SmFilletCorner::Create`: the corner for `vertex` whose kind follows from the
    /// number of edges around the vertex and how many of them are filleted
    /// (`solver_eus`, outward edge uses at the vertex). Its tolerances are the smallest
    /// approximation and tangency tolerances of the solvers of `solver_eus`; it is a
    /// chamfer corner when all of them generate linear cross sections. `None` for
    /// corner cases upstream does not implement.
    ///
    /// # Errors
    ///
    /// [`SolidError::InvalidInput`] for an empty `solver_eus`, an edge use without a
    /// clockwise neighbour, radial partner or edge, a filleted edge use without a
    /// solver (or a solver id past `solvers`) or a solver without surface generator
    /// (upstream dereferences them), and a walk that does not close; those of the
    /// sector convexity test; [`SolidError::Unported`] (module docs). Not upstream
    /// (WR-710), [`SolidError::Unsupported`] with the reason [`MIXED_CORNER_RAILS_CROSS`] for a 3x2
    /// mixed-convexity corner whose two filleted edges leave the vertex along one
    /// tangent, so their rails cross before the corner. [`SolidError::Unsupported`] with
    /// the reason [`MIXED_CORNER_RAILS_CROSS`] too for a vertex whose every edge is filleted,
    /// a convex and a concave one leaving it so along one face; with
    /// the reason [`MIXED_CORNER_OF_FOUR_EDGES`] for a convex and a concave blend at a
    /// vertex of four edges that are not the blend corner's Mixed one (#10876). Those of
    /// the Mixed classification ([`crate::blend::blend_corner::mixed::classify_mixed`]),
    /// which says "not mixed" as a value (#19829).
    pub fn create(
        k: &Kernel,
        b: &mut Brep,
        vertex: VertexId,
        solver_eus: &[EdgeuseId],
        exec: &FilletExecutiveData,
        solvers: &[FilletSolver],
    ) -> Result<Option<Self>> {
        Self::create_with_solver_lookup(
            k,
            b,
            vertex,
            solver_eus,
            &exec.earlier_pass_faces,
            // the base solvers do not tell a variable-radius law: none is taken as constant
            |_| false,
            |edge_use| {
                exec.fillet_solver_of_edgeuse(edge_use)
                    .and_then(|id| usize::try_from(id.0).ok())
                    .and_then(|i| solvers.get(i))
                    .ok_or_else(|| invalid(OP_CREATE, "filleted edge use without fillet solver"))
            },
        )
    }

    /// `SmFilletCorner::Create` using the executive's live solver objects.
    ///
    /// `earlier_pass_faces` are the faces an earlier pass of the same blend made
    /// (`EndAtSmoothVertex`'s `cpExec`, the fork's 9822462); empty without one.
    /// `solver_of` resolves each filleted edge use to its actual borrowed solver
    /// base. Lookups occur in `solver_eus` order after the topology walk, where the
    /// native factory reads tolerances and the surface generator. No solver is copied.
    /// `constant_offsets` tells whether an edge use's solver keeps its offsets constant
    /// along the edge (`OffsetRadiiCanChange` false: rounds and the two-offset chamfers, by
    /// construction): only such blends may take the second-order Join bound
    /// (`blend_corner::join_gap`, #13911).
    ///
    /// # Errors
    ///
    /// Those of [`Self::create`] and `solver_of`; the first lookup failure stops
    /// construction before any later solver is requested.
    pub fn create_with_solver_lookup<'solver>(
        k: &Kernel,
        b: &mut Brep,
        vertex: VertexId,
        solver_eus: &[EdgeuseId],
        earlier_pass_faces: &[FaceId],
        constant_offsets: impl Fn(EdgeuseId) -> bool,
        solver_of: impl Fn(EdgeuseId) -> Result<&'solver FilletSolver>,
    ) -> Result<Option<Self>> {
        Self::create_noting_roll_overs(
            k,
            b,
            vertex,
            solver_eus,
            earlier_pass_faces,
            crate::blend::blend_corner::end::SteepEnds::default(),
            constant_offsets,
            solver_of,
            None,
        )
    }

    /// [`Self::create_with_solver_lookup`], noting in `roll_overs` (when given) the vertex it
    /// refuses as a convex and a concave round meeting at four edges
    /// ([`MIXED_CORNER_OF_FOUR_EDGES`]) where that vertex is the blend corner's Roll-over
    /// ([`crate::blend::blend_corner::rollover::classify_roll_over`]; not upstream, #10876).
    /// The refusal is the same either way: the Roll-over is built by the caller, in two
    /// passes.
    ///
    /// # Errors
    ///
    /// Those of [`Self::create_with_solver_lookup`] and the classification.
    #[allow(clippy::too_many_arguments)]
    pub fn create_noting_roll_overs<'solver>(
        k: &Kernel,
        b: &mut Brep,
        vertex: VertexId,
        solver_eus: &[EdgeuseId],
        earlier_pass_faces: &[FaceId],
        steep: crate::blend::blend_corner::end::SteepEnds<'_>,
        constant_offsets: impl Fn(EdgeuseId) -> bool,
        solver_of: impl Fn(EdgeuseId) -> Result<&'solver FilletSolver>,
        mut roll_overs: Option<&mut Vec<crate::blend::blend_corner::rollover::RollOver>>,
    ) -> Result<Option<Self>> {
        // get number of edgeuses connected to this vertex to be filleted
        let total_solver_eus = solver_eus.len();

        // locals
        let mut is_open_end_corner = false;
        let mut is_chamfer_corner = true;
        let mut is_constant_round_corner = true;

        // get first to-be-filleted edgeuse connected to vertex
        let start_eu = *solver_eus
            .first()
            .ok_or_else(|| invalid(OP_CREATE, "no edge use to fillet"))?;

        // Create array of all outward edgeuses connected to unique edges that surround the corner
        let mut all_eus = vec![start_eu];
        let mut eu = start_eu;
        let edge_of = |b: &Brep, eu: EdgeuseId| -> Result<EdgeId> {
            eu1::edge(b, eu)?.ok_or_else(|| invalid(OP_CREATE, "edge use without edge"))
        };
        let mut steps = 0usize;
        let max_steps = b.edgeuses().len();
        loop {
            steps += 1;
            if steps > max_steps.saturating_add(1) {
                return Err(invalid(OP_CREATE, "walk around the vertex does not close"));
            }
            // get edgeuse neighbors circuling this vertex and march to next radial neighbor
            let eu0 = eu; // edgeuse starting at vertex
            let eu1_ = eu1::cw_edgeuse(b, eu0)?
                .ok_or_else(|| invalid(OP_CREATE, "edge use without clockwise neighbour"))?; // edgeuse in same loop ending at vertex
            let eu2_ = eu1::radial(b, eu1_)?
                .ok_or_else(|| invalid(OP_CREATE, "edge use without radial partner"))?; // next edgeuse starting at vertex in same region
            eu = eu2_;

            // quit - when we get back to StartEU
            if eu == start_eu {
                break;
            }

            // skip strut edgeuses
            if eu1::edge(b, eu0)? == eu1::edge(b, eu1_)? {
                continue;
            }

            // skip edgeuses that duplicate an edge - happens on closed curves
            let e = eu1::edge(b, eu)?;
            let mut found = false;
            for &eu3 in &all_eus {
                if e == eu1::edge(b, eu3)? {
                    found = true;
                    break;
                }
            }
            if found {
                continue;
            }

            // lamina edges have OpenEndCorners
            if eu1::edge_is_lamina(b, edge_of(b, eu)?)? {
                is_open_end_corner = true;
            }

            // If we have mixed convexity, pEU may not match the edgeuse in
            // pSolverEUs, use the one in pSolverEUs instead
            let mut solver_eu = None;
            for &s in solver_eus {
                if eu != s && e == eu1::edge(b, s)? {
                    // SM_DBG_WARN: CONFUSED CLASSIFICATION OF CORNER VERTEX
                    solver_eu = Some(s);
                    break; // mixed convexity
                }
            }
            all_eus.push(solver_eu.unwrap_or(eu));
        } // end while(TRUE) adding outward edgeuses to pAllEUs list

        // get total number of outward edgeuses connected to unique edges that are connected to vertex
        let total_eus = all_eus.len();

        // 3D tolerance for corner patch creation
        let mut approx_tol_3d = SM_BIG_DOUBLE;
        // Angle tol for tangent field approximation
        let mut tangency_tol_radians = SM_BIG_DOUBLE;

        // for every to-be-filleted edgeuse connected to vertex:
        // Collect max tolerances and check for Chamfer corner.
        for &edge_use in solver_eus {
            let solver = solver_of(edge_use)?;
            let tol = solver.approx_tol_3d;
            let tan_tol = solver.tangency_tolerance;

            // save tightest tolerance value
            if tol < approx_tol_3d {
                approx_tol_3d = tol;
            }
            if tan_tol < tangency_tol_radians {
                tangency_tol_radians = tan_tol;
            }

            // when any to-be-filleted edgeuse is not linear - this it not a ChamferCorner
            if is_chamfer_corner {
                let fsg = solver
                    .fsg
                    .as_ref()
                    .ok_or_else(|| invalid(OP_CREATE, "fillet solver without surface generator"))?;
                if fsg.fillet_surface_generator_type() != FilletSurfaceGeneratorType::Linear {
                    is_chamfer_corner = false;
                }
            }
            is_constant_round_corner &= constant_offsets(edge_use)
                && solver.fsg.as_ref().is_some_and(|generator| {
                    generator.fillet_surface_generator_type()
                        == FilletSurfaceGeneratorType::Circular
                });
        }
        let can_join_at_cliff = is_chamfer_corner || is_constant_round_corner;

        let tan_tol_deg = rad_to_deg(tangency_tol_radians);
        let make = |kind| {
            Self::new(
                kind,
                Some(vertex),
                Some(solver_eus.to_vec()),
                Some(all_eus.clone()),
                approx_tol_3d,
                tangency_tol_radians,
            )
        };

        // the fork's SmBlendCorner(..., eEvent, SM_BT_MITRE), its End's kind set (SetEnd)
        let blend_corner = |kind, event, end| {
            let mut c = make(kind);
            c.blend = Some(crate::blend::blend_corner::BlendCorner {
                event,
                turn: crate::blend::blend_corner::BlendTurn::Mitre,
                end,
            });
            c
        };

        // switch on number of to-be-filleted edgeuses connected to vertex
        let runs_up = std::cell::Cell::new(false);
        let mut corner = match total_solver_eus {
            0 => None,
            1 => {
                let eu0 = start_eu;
                let e = edge_of(b, eu0)?;
                if edge::is_closed(b, e)? {
                    // The fork's (WR-697, smlib#79 step 4d, 543d25a): a closed edge meeting
                    // itself G1 is the blend corner's Join (its shared section)
                    let cliff_join = if can_join_at_cliff {
                        super::topology::join::tangent_cliff_join(
                            k,
                            b,
                            vertex,
                            solver_eus,
                            &all_eus,
                            tan_tol_deg,
                        )?
                    } else {
                        None
                    };
                    match (cliff_join, total_eus) {
                        (Some(event), _) => Some(blend_corner(
                            FilletCornerKind::NByTwo,
                            event,
                            BlendEnd::OnEndFace,
                        )),
                        (None, 1..=3) => {
                            if test_g1_continuity(k, b, vertex, e, e, tan_tol_deg)? {
                                Some(blend_corner(
                                    FilletCornerKind::NByTwo,
                                    BlendCornerEvent::Join,
                                    BlendEnd::OnEndFace,
                                ))
                            } else if total_eus == 1 {
                                None // MSG: Corner Case Not Implemented
                            } else {
                                // Not the fork's (#2349): at an angle it is the blend
                                // corner's Turn, Mitred: the blend meets itself on its
                                // mitre (in place of SmFilletNx1ClosedCorner)
                                Some(blend_corner(
                                    FilletCornerKind::NByTwo,
                                    BlendCornerEvent::Turn,
                                    BlendEnd::OnEndFace,
                                ))
                            }
                        }
                        _ => None, // MSG: Corner Case Not Implemented
                    }
                } else {
                    // the blend's size, where it is one all along the edge (#41815)
                    let mut size = None;
                    if steep.may {
                        use crate::blend::blend_corner::end::SteepSize;
                        let solver = solver_of(eu0)?;
                        if let Some([a, b]) = solver.station_setbacks() {
                            size = Some(SteepSize::Setback(a.max(b)));
                        } else if constant_offsets(eu0) {
                            let mut radius = 0.0_f64;
                            for rail in 0..2 {
                                if let Some(s) = solver.surface(rail)? {
                                    radius = radius.max(s.surface.offset_distance().abs());
                                }
                            }
                            size = (radius > 0.0).then_some(SteepSize::Ball(radius));
                        }
                    }
                    // The fork's (WR-697, 53c47b8): one blend ending at the vertex is the
                    // blend corner's End, its kind chosen here; the three kinds are the
                    // degenerate, open and Nx1 corners' constructions, moved unchanged
                    // Not upstream (#16948): so is a round that rides an edge running
                    // tangentially into its own at the vertex (`FilletSolver::point_ride`)
                    if crate::blend::ride_to_point::fades_out_at(solver_of(eu0)?, vertex)
                        || check_nx1_degeneracy(k, b, vertex, eu0)?
                    {
                        Some(blend_corner(
                            FilletCornerKind::Degenerate,
                            BlendCornerEvent::End,
                            BlendEnd::RunsOut,
                        ))
                    } else if is_open_end_corner {
                        Some(blend_corner(
                            FilletCornerKind::Open,
                            BlendCornerEvent::End,
                            BlendEnd::Open,
                        ))
                    } else {
                        use crate::blend::blend_corner::end::{
                            bend, end_at_smooth_vertex, end_at_smooth_vertex_or_steep_end,
                            SteepEnds,
                        };
                        let smooth = end_at_smooth_vertex(
                            k,
                            b,
                            vertex,
                            eu0,
                            &all_eus,
                            tan_tol_deg,
                            earlier_pass_faces,
                        )?;
                        let past = if smooth && constant_offsets(eu0) {
                            bend::ends_on_the_face_past_a_bend(
                                k,
                                b,
                                vertex,
                                eu0,
                                &all_eus,
                                &|eu| solver_of(eu).ok(),
                            )?
                        } else {
                            bend::PastBend::Blocked
                        };
                        // where an edge past the bend is too short for that End, the blend may
                        // run up the steep end face, over the edge's far end (#41815)
                        let stops = smooth
                            && (past != bend::PastBend::TooShort
                                || end_at_smooth_vertex_or_steep_end(
                                    k,
                                    b,
                                    vertex,
                                    eu0,
                                    &all_eus,
                                    tan_tol_deg,
                                    earlier_pass_faces,
                                    SteepEnds {
                                        size,
                                        taken: Some(&runs_up),
                                        ..steep
                                    },
                                )?);
                        if let bend::PastBend::Ends(reach) = past {
                            // Not the fork's (tangency-labs/solidcraft#43530): the edge bends at
                            // the vertex, a corner of the part: the End is on the face past it,
                            // and every later step of this corner takes the bend as one
                            let mut corner = blend_corner(
                                FilletCornerKind::NByOne,
                                BlendCornerEvent::End,
                                BlendEnd::OnEndFace,
                            );
                            corner.tangency_tol_radians = tangency_tol_radians
                                .min(crate::blend::blend_corner::end::bend::SMOOTH_BEND);
                            corner.bend_reach = reach;
                            Some(corner)
                        } else if stops {
                            // The fork's (41a39ec): a blended edge running on tangentially into
                            // an edge of its convexity not blended ends at the smooth vertex,
                            // cut square to its edge there (MakeEndAtSmoothVertex: its own
                            // construction, a blend corner of type SM_FCR_BLEND)
                            Some(blend_corner(
                                FilletCornerKind::NByTwo,
                                BlendCornerEvent::End,
                                BlendEnd::AtSmooth,
                            ))
                        } else {
                            // Not the fork's (#29842): a blended edge continuing tangentially into
                            // an edge of the opposite convexity where its other side meets a knife
                            // edge folded away from the blend (e.g. a tab overhanging a rounded
                            // edge) has no transverse end face; cap it on the plane through the
                            // vertex (`MakeEndAtSmoothVertex`). If the curvature probe is
                            // `Unmeasurable`, keep the existing `NByOne` path rather than turning
                            // an existing corner into a failure.
                            match crate::blend::blend_corner::end::end_at_knife_overhang(
                                k,
                                b,
                                vertex,
                                eu0,
                                &all_eus,
                                tan_tol_deg,
                                earlier_pass_faces,
                            )? {
                                crate::blend::blend_corner::end::KnifeOverhang::Capped => {
                                    Some(blend_corner(
                                        FilletCornerKind::NByTwo,
                                        BlendCornerEvent::End,
                                        BlendEnd::Capped,
                                    ))
                                }
                                crate::blend::blend_corner::end::KnifeOverhang::NotApplicable
                                | crate::blend::blend_corner::end::KnifeOverhang::Unmeasurable => {
                                    Some(blend_corner(
                                        FilletCornerKind::NByOne,
                                        BlendCornerEvent::End,
                                        BlendEnd::OnEndFace,
                                    ))
                                }
                            }
                        }
                    }
                }
            }
            2 => {
                let eu0 = start_eu;
                let eu1_ = *solver_eus
                    .get(1)
                    .ok_or_else(|| invalid(OP_CREATE, "second filleted edge use"))?;
                // The fork's (WR-665, tangency-labs/smlib@e418750): no two-edge corner is
                // built where an edge not blended there is a knife edge (its faces folded
                // back on each other, as where a hole's wall touches the bottom face along
                // a line): the corners take its faces to meet at an angle.
                let mut knife = false;
                let e0 = edge_of(b, eu0)?;
                let e1 = edge_of(b, eu1_)?;
                for &other in &all_eus {
                    if knife {
                        break;
                    }
                    let e = edge_of(b, other)?;
                    if e != e0
                        && e != e1
                        && crate::blend::fillet_solver::p5::is_knife_edge(
                            k,
                            b,
                            e,
                            tangency_tol_radians,
                        )?
                    {
                        knife = true;
                    }
                }
                if knife {
                    None // MSG: Corner Case Not Implemented
                } else {
                    match total_eus {
                        // two edges: we can handle this only if they continue each other
                        2 => {
                            let e0 = edge_of(b, eu0)?;
                            let e1 = edge_of(b, eu1_)?;
                            if test_g1_continuity(k, b, vertex, e0, e1, tan_tol_deg)? {
                                // The fork's (WR-697, 68e039c): two edges continuing each
                                // other alone at the vertex are the blend corner's Join
                                // (its shared section)
                                Some(blend_corner(
                                    FilletCornerKind::NByTwo,
                                    BlendCornerEvent::Join,
                                    BlendEnd::OnEndFace,
                                ))
                            } else if p1::check_nx1_degeneracy_status_tol(
                                k,
                                b,
                                vertex,
                                eu0,
                                tan_tol_deg.min(crate::geom::tol::ANG_TOL_DEG),
                            )?? {
                                // Not upstream (#16654): two edges of one pair of faces meet
                                // at an angle only where those faces touch tangentially (two
                                // tubes of one radius), and both blends shrink to the vertex
                                // there: the blend corner's Turn, its mitre the vertex
                                let mut c = blend_corner(
                                    FilletCornerKind::NByTwo,
                                    BlendCornerEvent::Turn,
                                    BlendEnd::OnEndFace,
                                );
                                c.pinch = true;
                                Some(c)
                            } else {
                                None // MSG: Corner Case Not Implemented
                            }
                        }
                        3 | 4 => {
                            let opposite = total_eus == 3
                                && eu2::is_convex_radial_sector(k, b, eu0, 4, false, 0.0)?
                                    != eu2::is_convex_radial_sector(k, b, eu1_, 4, false, 0.0)?;
                            // The fork's (WR-697, 6fd0411; smlib#82): a convex and a
                            // concave blend continuing each other across a tangent
                            // seam are the blend corner's Mixed
                            // (SmBlendCorner::ClassifyMixed). "Not mixed" is its
                            // `false`; its errors are failures and pass on (#19829).
                            // Four edges (not the fork's, #2953): the seam's line run
                            // on past the vertex as an edge; any other vertex of four
                            // goes on below.
                            // A blended sheet edge bounds no material, so this corner is
                            // neither the Mixed one nor the 3x2 one below: no corner
                            // (MSG: Corner Case Not Implemented), as before #19829, when
                            // the classification's convexity test failed on it.
                            // A loop use without a shell or region is refused, as the
                            // convexity test refused it.
                            if opposite {
                                let bounds = [
                                    edge_bounds_material_linked(b, edge_of(b, eu0)?)?,
                                    edge_bounds_material_linked(b, edge_of(b, eu1_)?)?,
                                ];
                                if !bounds[0] || !bounds[1] {
                                    return Ok(None);
                                }
                            }
                            let mixed = if opposite || total_eus == 4 {
                                let lookup = |eu: EdgeuseId| solver_of(eu).ok();
                                crate::blend::blend_corner::mixed::classify_mixed(
                                    k,
                                    b,
                                    vertex,
                                    solver_eus,
                                    &all_eus,
                                    &lookup,
                                    tan_tol_deg,
                                )?
                            } else {
                                false
                            };
                            // Not upstream (#10876): of four edges, a convex and a concave
                            // blend that are not the Mixed corner have no corner. The
                            // Turn below is for blends of one convexity: on their common
                            // face a convex blend lies in the material and a concave one
                            // outside it, so the two meet only on that face, at any size,
                            // and there is no crossing to mitre them on.
                            if !mixed
                                && total_eus == 4
                                && eu2::is_convex_radial_sector(k, b, eu0, 4, false, 0.0)?
                                    != eu2::is_convex_radial_sector(k, b, eu1_, 4, false, 0.0)?
                            {
                                // a classification that fails is no Roll-over: the
                                // refusal stands (a ledge, cusp or notch, #23148, is
                                // noted and built in two passes)
                                if let Some(noted) = roll_overs.as_mut() {
                                    match crate::blend::blend_corner::rollover::classify_roll_over(
                                        k,
                                        b,
                                        vertex,
                                        solver_eus,
                                        &all_eus,
                                        tan_tol_deg,
                                    ) {
                                        Ok(Some(found)) => noted.push(found),
                                        Err(e) if e.is_unported_or_cancelled() => return Err(e),
                                        Ok(None) | Err(_) => {}
                                    }
                                }
                                return Err(SolidError::Unsupported {
                                    operation: OP_CREATE,
                                    reason: MIXED_CORNER_OF_FOUR_EDGES,
                                });
                            }
                            if mixed {
                                let mut c = make(FilletCornerKind::NByTwo);
                                c.blend = Some(crate::blend::blend_corner::BlendCorner {
                                    event: BlendCornerEvent::Mixed,
                                    turn: crate::blend::blend_corner::BlendTurn::Mitre,
                                    end: BlendEnd::OnEndFace,
                                });
                                return Ok(Some(c));
                            }
                            if opposite {
                                // Not upstream (WR-710, #2256):
                                // where the two edges leave the vertex along one tangent,
                                // their common face closes to a cusp there and the rails
                                // cross before the corner; the corner patch built across
                                // them leaves the faces, so the corner is refused.
                                if mixed_corner_rails_cross(
                                    k,
                                    b,
                                    vertex,
                                    edge_of(b, eu0)?,
                                    edge_of(b, eu1_)?,
                                    tan_tol_deg,
                                )? {
                                    return Err(SolidError::Unsupported {
                                        operation: OP_CREATE,
                                        reason: MIXED_CORNER_RAILS_CROSS,
                                    });
                                }
                                // Not upstream (SolidCraft #23136, #35737): two chamfers'
                                // corner gets its closing face (`create_planar_surface` of
                                // the start vertices of its fillet edges) where the faces at
                                // the vertex other than the chamfered edges' common face are
                                // planes, or where the edge left sharp is a line: three of
                                // those vertices lie on it, so the plane through them and the
                                // rails' crossing holds the whole of it, whatever its two
                                // faces are. Measured with a cylinder as the common face and
                                // as one or both of the others: the body checks and the
                                // volume gained is the integral's within 1e-8
                                let mut c = make(FilletCornerKind::ThreeByTwoMixed);
                                c.chamfer = is_chamfer_corner
                                    && (faces_off_the_common_one_are_planes(
                                        b,
                                        vertex,
                                        edge_of(b, eu0)?,
                                        edge_of(b, eu1_)?,
                                    )? || sharp_edge_is_a_line(k, b, solver_eus, &all_eus)?);
                                Some(c)
                            } else if pinched_across_smooth_edges(
                                k,
                                b,
                                vertex,
                                [eu0, eu1_],
                                &all_eus,
                                tan_tol_deg,
                            )? {
                                // Not upstream (#31367): the pinch (#16654, #31207) where the
                                // only other edges are ones the faces run on into smoothly
                                // (a revolved boss's own seam): the blends shrink to the
                                // vertex, so no join or mitre is built there
                                let mut c = blend_corner(
                                    FilletCornerKind::NByTwo,
                                    BlendCornerEvent::Turn,
                                    BlendEnd::OnEndFace,
                                );
                                c.pinch = true;
                                Some(c)
                            } else {
                                // The fork's (WR-697, smlib#79 step 4b, 74e9beb): two blends of
                                // one convexity among three or four edges are the blend
                                // corner's (SmBlendCorner::Classify: a Turn or a Join), built
                                // by the two-blend construction moved from SmFilletNx2Corner
                                // the blends join only where their sections at the joint
                                // vertex stand strictly within the B-rep's intersection
                                // tolerance, which the check holds every vertex to (#16627;
                                // `blend_corner::join_within_xsect_tolerance_deg`), a first-order
                                // gap only where the shared section lies behind the second
                                // blend's end; over it the gap is of second order (#13911;
                                // `blend_corner::join_gap`)
                                let mut size = 0.0_f64;
                                let mut blends = Vec::with_capacity(2);
                                for &eu in solver_eus {
                                    let solver = solver_of(eu)?;
                                    size = size.max(round_size(solver)?);
                                    let mut faces = [(None, 0.0); 2];
                                    for (rail, slot) in faces.iter_mut().enumerate() {
                                        let face = match solver.edgeuse(rail)? {
                                            Some(rail_eu) => eu1::face(b, rail_eu)?,
                                            None => None,
                                        };
                                        // only offsets fixed along the edge are a
                                        // constant reach: rounds, and two-distance and
                                        // distance-angle chamfers (constant-radius
                                        // solvers whose two offsets are fixed once at
                                        // preparation, `session::two_offsets`), by
                                        // construction. A variable-radius law, or a
                                        // constant-distance section (its offsets solved
                                        // per section), gets no offset, so the over-side
                                        // bound refuses it
                                        let offset = if constant_offsets(eu) {
                                            solver.surface(rail)?.map_or(f64::NAN, |s| {
                                                s.surface.offset_distance().abs()
                                            })
                                        } else {
                                            f64::NAN
                                        };
                                        *slot = (face, offset);
                                    }
                                    blends.push(crate::blend::blend_corner::join_gap::JoinBlend {
                                        eu,
                                        faces,
                                    });
                                }
                                let xsect_tol =
                                    crate::topology::vertex::corner::xsect_tol_3d_of_brep(k, b);
                                let behind_deg =
                                    crate::blend::blend_corner::join_within_xsect_tolerance_deg(
                                        size,
                                        xsect_tol,
                                        tan_tol_deg,
                                    );
                                let join_deg = match blends.as_slice() {
                                    [first, second] => {
                                        crate::blend::blend_corner::join_gap::join_tolerance_deg(
                                            k,
                                            b,
                                            vertex,
                                            [first, second],
                                            &all_eus,
                                            xsect_tol,
                                            tan_tol_deg,
                                            behind_deg,
                                        )?
                                    }
                                    _ => behind_deg,
                                };
                                let mut blend = crate::blend::blend_corner::classify(
                                    k,
                                    b,
                                    Some(vertex),
                                    solver_eus,
                                    &all_eus,
                                    tan_tol_deg,
                                    join_deg,
                                )?;
                                // Not the fork's: two blends rolled over (the whole edge,
                                // `session/tangent_rollover.rs`) onto the faces the other runs
                                // on, so that once rolled both run on the same two faces and
                                // continue each other at the vertex, are one round there: their
                                // spines are the one curve where those faces' offsets meet, and
                                // a section through the vertex is each one's ball. The edge
                                // between their faces as given (a sliver beside the face
                                // beyond, a quarter of a degree off it) no longer stands
                                // between them: a Join, its section's end on the face both
                                // roll on (`join::rolled_sides`).
                                if !blend.is_join()
                                    && rolled_onto_one_pair(
                                        k,
                                        b,
                                        vertex,
                                        solver_eus,
                                        &solver_of,
                                        tan_tol_deg,
                                    )?
                                {
                                    blend.event = BlendCornerEvent::Join;
                                }
                                if can_join_at_cliff && !blend.is_join() {
                                    if let Some(event) = super::topology::join::tangent_cliff_join(
                                        k, b, vertex, solver_eus, &all_eus, join_deg,
                                    )? {
                                        blend.event = event;
                                    }
                                }
                                let mut c = make(FilletCornerKind::NByTwo);
                                c.blend = Some(blend);
                                c.join_tol_deg = join_deg;
                                Some(c)
                            }
                        }
                        // Not upstream (#31207): the pinch above (#16654) where each side's face is
                        // split by edges it runs on into smoothly (a torus's seam, one
                        // cylinder cut in pieces), so more than four edges meet: no other
                        // corner is built at such a vertex.
                        _ if pinched_across_smooth_edges(
                            k,
                            b,
                            vertex,
                            [eu0, eu1_],
                            &all_eus,
                            tan_tol_deg,
                        )? =>
                        {
                            let mut c = blend_corner(
                                FilletCornerKind::NByTwo,
                                BlendCornerEvent::Turn,
                                BlendEnd::OnEndFace,
                            );
                            c.pinch = true;
                            Some(c)
                        }
                        // Not upstream (tangency-labs/solidcore#3466): a concave blend whose
                        // face narrows to the point where its rim touches the edge
                        // tangentially, its walls and cliffs split there by smooth edges (a
                        // mirrored or revolved boss on its plate): the section runs on through
                        // the vertex and the cliff, continued, trims the blend
                        _ if can_join_at_cliff => {
                            if let Some(event) = super::topology::join::tangent_cliff_join(
                                k,
                                b,
                                vertex,
                                solver_eus,
                                &all_eus,
                                tan_tol_deg,
                            )? {
                                Some(blend_corner(
                                    FilletCornerKind::NByTwo,
                                    event,
                                    BlendEnd::OnEndFace,
                                ))
                            } else if solver_eus.iter().all(|&eu| constant_offsets(eu))
                                && pinched_among_tangent_faces(k, b, vertex, &all_eus, tan_tol_deg)?
                            {
                                // Not upstream (#37786): the pinch above where the edges between
                                // the blends are sharp but fade out at the vertex too, as an
                                // earlier pair of chamfers' edges do where two creases cross
                                let mut c = blend_corner(
                                    FilletCornerKind::NByTwo,
                                    BlendCornerEvent::Turn,
                                    BlendEnd::OnEndFace,
                                );
                                c.pinch = true;
                                Some(c)
                            } else {
                                None // MSG: Corner Case Not Implemented
                            }
                        }
                        _ => None, // MSG: Corner Case Not Implemented
                    }
                }
            }
            _ => {
                if total_solver_eus == 3 && total_eus == 4 {
                    Some(make(FilletCornerKind::FourByThree))
                } else if total_eus != total_solver_eus {
                    // Basically, we are handling NxN cases here
                    None // MSG: Corner Case Not Implemented
                } else {
                    let mut concave_eus: Vec<EdgeuseId> = Vec::new();
                    if !is_chamfer_corner {
                        concave_eus = find_concave_edgeuses(k, b, vertex, &all_eus)?;
                    }
                    // Not upstream (#39005): as for the 3x2 corner above (#2256), where a convex
                    // and a concave edge of one face leave the vertex along one tangent, the
                    // face closes to a point there and the rails cross before the corner. A
                    // post whose foot touches its bar's rim does so twice over: the rim comes
                    // in, touches the foot and leaves again. The corner patch over the four
                    // sections, set back from the vertex, stood out past the bar's side. A
                    // check that fails says nothing: the corner is classified as without it
                    let rails_cross = !is_chamfer_corner
                        && ignored(rails_cross_beside_a_closing_face(
                            k,
                            b,
                            vertex,
                            solver_eus,
                            tan_tol_deg,
                        ))?
                        .unwrap_or(false);
                    let crossing = || SolidError::Unsupported {
                        operation: OP_CREATE,
                        reason: MIXED_CORNER_RAILS_CROSS,
                    };
                    if concave_eus.is_empty() {
                        let mut c = make(FilletCornerKind::ConvexNByN);
                        c.chamfer = is_chamfer_corner; // SetChamfer
                                                       // Not upstream (#35160): the pinch (#16654) of every edge at the
                                                       // vertex, as where two creases cross and their faces turn tangent
                                                       // there: each blend shrinks to the vertex, so on each face its rails
                                                       // meet at the vertex itself (not where the rails, run on past it,
                                                       // cross), and the corner has no patch
                                                       // A chamfer of constant offsets shrinks as a round does (#37786); one of
                                                       // constant width does not.
                        let mut pinched =
                            !is_chamfer_corner || solver_eus.iter().all(|&eu| constant_offsets(eu));
                        for &eu in solver_eus {
                            if !pinched {
                                break;
                            }
                            pinched =
                                p1::check_nx1_degeneracy_status(k, b, vertex, eu)?.unwrap_or(false);
                        }
                        // each blend shrinking to the vertex, no rail runs on past it
                        if rails_cross && !pinched {
                            return Err(crossing());
                        }
                        c.pinch = pinched;
                        Some(c)
                    } else {
                        if rails_cross {
                            return Err(crossing());
                        }
                        Some(make(FilletCornerKind::ConcaveNByN))
                    }
                }
            }
        };
        if let Some(c) = corner.as_mut().filter(|_| runs_up.get()) {
            c.runs_up = matches!(&c.blend, Some(b) if b.end == BlendEnd::OnEndFace);
            if let Some(taken) = steep.taken.filter(|_| c.runs_up) {
                taken.set(true);
            }
        }
        Ok(corner)
    }

    // ---- SmFilletCorner::CalcCornerGeom ----------------------------------------------

    /// `SmFilletCorner::CalcCornerGeom`: builds the corner patch (`CreateCornerPatch`)
    /// unless the corner is a bevel between several fillets or has fewer than three
    /// fillet edges.
    ///
    /// # Errors
    ///
    /// Those of [`FilletCorner::create_corner_patch`].
    pub fn calc_corner_geom(&mut self, env: &mut CornerEnv<'_>) -> Result<()> {
        self.calc_corner_geom_with(env, |corner, env| corner.create_corner_patch(env))
    }

    /// Apply the native corner-patch predicate before lending the actual patch context.
    ///
    /// # Errors
    /// Those of the actual concrete patch operation when a patch is needed.
    pub fn calc_corner_geom_with<C>(
        &mut self,
        context: &mut C,
        create_patch: impl FnOnce(&mut Self, &mut C) -> Result<()>,
    ) -> Result<()> {
        let total_edges = self.edges.len();
        let fillet_edges = self.solver_eus.as_ref().map_or(0, Vec::len);

        // no work - Bevel corner or degenerate corner
        // (the fork's, WR-644: a bevel with a gap to fill on a side face's continuation,
        // `m_bBevelGapPatch`, builds the gap's patch)
        // Not upstream (SolidCraft #23136): two chamfers of opposite convexity meet in one
        // point only, their rails' crossing, so a bevel has no mitre there: their corner has
        // a face
        let mixed_chamfers = self.kind == FilletCornerKind::ThreeByTwoMixed && self.chamfer;
        let mitred = self.bevel && fillet_edges > 1 && !self.bevel_gap_patch && !mixed_chamfers;
        if mitred || total_edges < 3 {
            return Ok(());
        }

        // Otherwise, pass the call along to build a Corner->FilletSurface and store it in m_vSurfaces
        create_patch(self, context)
    }

    // ---- CreateCornerPatch -----------------------------------------------------------

    /// `CreateCornerPatch` (virtual): the 3x2 mixed-convexity, Nx1 (and open) and Nx2
    /// overrides, the default patch for every other kind.
    ///
    /// # Errors
    ///
    /// Those of the selected implementation.
    pub fn create_corner_patch(&mut self, env: &mut CornerEnv<'_>) -> Result<()> {
        env.k
            .check_cancelled("blend::fillet_corner::p3::create_corner_patch")?;
        // the fork's SmBlendCorner::CreateCornerPatch: a Join has no patch of its own, and
        // every End's is CreateEndPatchOfEnd, the Nx1 corner's moved (WR-697, 543d25a,
        // 53c47b8)
        if self
            .blend
            .is_some_and(crate::blend::blend_corner::BlendCorner::is_join)
        {
            return Ok(());
        }
        // the fork's (41a39ec): an End at a smooth vertex's patch is its cap; so is a capped
        // End's whose rail never reaches its side edge
        if self
            .blend
            .is_some_and(crate::blend::blend_corner::BlendCorner::has_end_cap)
        {
            let built = env.with_patch_env(|env| {
                crate::blend::blend_corner::end::create_end_cap_patch(self, env)
            })?;
            if !built {
                // the fork notes the cap's failure (SM_FILERR_VERTEX_PROBLEM), as the
                // session's path does
                env.exec.error.note_corner_error(
                    FilletErrorType::VertexProblem,
                    self.corner_type(),
                    FilStatus::Failure,
                    Some(self.kind.name()),
                    self.filleted_vertex()
                        .map(ExecutiveErrorObject::TargetVertex),
                    [None, None],
                    [None, None],
                    Some(crate::blend::blend_corner::end::SMOOTH_END_CAP_FAILED),
                );
                // (the cap's face error is not passed back by `create_end_cap_patch`)
                return Err(patch_miss(
                    "SmBlendCorner::CreateEndPatchOfEnd",
                    CornerPatchMiss::FaceNotMade,
                ));
            }
            return Ok(());
        }
        if self
            .blend
            .is_some_and(crate::blend::blend_corner::BlendCorner::is_end)
        {
            return self.create_corner_patch_nx1(env);
        }
        match self.kind {
            FilletCornerKind::ThreeByTwoMixed => self.create_corner_patch_3x2(env),
            FilletCornerKind::NByOne | FilletCornerKind::Open => self.create_corner_patch_nx1(env),
            FilletCornerKind::NByTwo => self.create_corner_patch_nx2(env),
            _ => self.create_corner_patch_default(env),
        }
    }

    /// `SmFilletCorner::CreateCornerPatch`: an analytic corner surface when one fits,
    /// else a three- or four-sided Coons patch over the corner's fillet edges (a
    /// three-sided one gets a degenerate point curve at the vertex selected for it),
    /// then the corner face (`MakeFaceBrep`).
    ///
    /// # Errors
    ///
    /// `SM_ERR` after noting a vertex-problem fillet error when `MakeFaceBrep` fails;
    /// those of [`FilletCorner::make_analytic_corner_surface`]; `SM_ERR_NULL_POINTER`
    /// for a fillet edge without fillet geometry where one is needed;
    /// [`SolidError::InvalidInput`] where upstream dereferences null or indexes past the
    /// corner's arrays; those of the point curves and `CreateCornerBlend`.
    pub fn create_corner_patch_default(&mut self, env: &mut CornerEnv<'_>) -> Result<()> {
        env.with_patch_env(|env| self.create_corner_patch_default_with(env))
    }

    /// [`FilletCorner::create_corner_patch_default`] against any [`CornerPatchEnv`].
    ///
    /// # Errors
    /// As [`FilletCorner::create_corner_patch_default`].
    #[allow(clippy::too_many_lines)] // one upstream routine
    pub fn create_corner_patch_default_with(
        &mut self,
        env: &mut CornerPatchEnv<'_, '_>,
    ) -> Result<()> {
        // if an AnalyticSurface can approx FilletCorner->Curves to tol,
        //   Make and store that AnalyticSurface in m_vSurfaces, and return TRUE
        // else return FALSE.
        let success = self.make_analytic_corner_surface_with(env)?;

        if !success {
            // When unable to create analytic corner - create COONS patch
            let mut init_index = 0usize;
            let mut total_edges = self.edges.len();
            let mut fv_of_degenerate_curve: Option<VertexId> = None; // used to indicate degenerate Curve of 3 sided patches

            // for corners with 3 edges - select a degenerate vertex (lInitIndex)
            if total_edges == 3 {
                // Select degenerate corner - Pay special attention to Nx2 corners
                let corner_type = self.corner_type();
                if corner_type == FilletCornerType::NByTwo
                    || corner_type == FilletCornerType::ThreeByTwoMixed
                    || corner_type == FilletCornerType::NByOne
                {
                    // for every corner vertex
                    for &fv in &self.vertices {
                        match env.pseudo.fillet_vertex(fv)?.fillet_vertex_type() {
                            FilletVertexType::RailXEdgeuse => {
                                if fv_of_degenerate_curve.is_none() {
                                    fv_of_degenerate_curve = Some(fv);
                                }
                            }
                            FilletVertexType::FilletXFillet => fv_of_degenerate_curve = Some(fv),
                            // the fork's IsEndOnEndFace() (53c47b8): the Nx1 corner's
                            // kind either way
                            FilletVertexType::OnVertex if self.kind == FilletCornerKind::NByOne => {
                                fv_of_degenerate_curve = Some(fv);
                            }
                            _ => {}
                        }
                    }
                }

                // when we have yet to select the degenerate corner
                let fv_degenerate = if let Some(fv) = fv_of_degenerate_curve {
                    fv
                } else {
                    // get distance between every filletCorner->FilletVertex pair
                    let vert = |i: usize| -> Result<VertexId> {
                        self.vertices
                            .get(i)
                            .copied()
                            .ok_or_else(|| invalid(OP_PATCH, "fewer than three corner vertices"))
                    };
                    let mut pnt_pnt_dist = [0.0f64; 4];
                    for (ii, d) in pnt_pnt_dist.iter_mut().enumerate().take(3) {
                        let next_vert = (ii + 1) % 3;
                        let pnt = env.pseudo.vertex_point(vert(ii)?)?;
                        *d = pnt.distance(env.pseudo.vertex_point(vert(next_vert)?)?);
                    }
                    pnt_pnt_dist[3] = pnt_pnt_dist[0];

                    // select degenerate vertex = vertex connected to edges most equal in length
                    let mut vert_of_deg_curve = 0usize;
                    let mut min_diff = (pnt_pnt_dist[2] - pnt_pnt_dist[0]).abs();
                    for (ii, w) in pnt_pnt_dist.windows(2).enumerate().take(2) {
                        let ii = ii + 1;
                        let &[prev, cur] = w else { continue };
                        let diff = (prev - cur).abs();
                        if diff < min_diff {
                            min_diff = diff;
                            vert_of_deg_curve = ii;
                        }
                    }

                    // set the Degenerate vertex pointer
                    vert(vert_of_deg_curve)?
                };
                fv_of_degenerate_curve = Some(fv_degenerate);

                // get index of degenerate vertex
                for ii in 0..3 {
                    let e = *self
                        .edges
                        .get(ii)
                        .ok_or_else(|| invalid(OP_PATCH, "corner edge index"))?;
                    if edge::vertex(env.pseudo.brep(), e)? == Some(fv_degenerate) {
                        init_index = ii; // Left curve index
                        break;
                    }
                }
            }
            // else for corners with 4 edges branch - set lInitIndex == EdgeOfType SM_FE_RAIL_RAIL_INTERPOLATION
            else if total_edges == 4 {
                for (ii, &fe) in self.edges.iter().enumerate() {
                    if env.pseudo.fillet_edge(fe)?.fillet_edge_type()
                        == FilletEdgeType::RailRailInterpolation
                    {
                        init_index = (ii + 1) % total_edges; // Left curve index
                        break;
                    }
                }
            }

            // Next - build ordered patch boundary arrays.
            let mut ordered_uv: Vec<Option<BSplineCurve>> = Vec::new();
            let mut ordered_3d: Vec<Option<Curve>> = Vec::new();
            // the fillet edge of each side (none for the degenerate side), to name a side
            // without curve
            let mut ordered_edges: Vec<Option<EdgeId>> = Vec::new();
            let mut orients: Vec<OrientType> = Vec::new();
            let mut ordered_surfs: Vec<Option<Surface>> = Vec::new();

            // Not upstream (WR-613; tangency-labs/smlib@7fd9fb0): the edges along a face
            // of the body (an original face), bit k for ordered edge k: the patch meets
            // those exactly at its corners
            let mut face_sides: u32 = 0;

            // for every edge - get edge shape as (neighborFace->Surface,UVTrimCurve) pair
            for ii in 0..total_edges {
                let fe = *self
                    .edges
                    .get((init_index + ii) % total_edges)
                    .ok_or_else(|| invalid(OP_PATCH, "corner edge index"))?;
                let prim_eu = primary_eu(env.pseudo, fe, OP_PATCH)?;
                let mate_eu = eu1::mate(env.pseudo.brep(), prim_eu)?;
                let mut ps_curve: Option<BSplineCurve> = None;
                let mut base_surface: Option<Surface> = None;

                // when build g1 patches - get UVTrimCurve and Surface
                if self.extended_surface_patch {
                    // when the edge has an OriginalFace
                    if let Some(orig_face) = env.pseudo.fillet_edge(fe)?.original_face() {
                        let mate_eu = mate_eu.ok_or_else(|| no_mate(OP_PATCH, prim_eu))?;
                        ps_curve = eu1::uv_trim_curve(env.pseudo.brep(), mate_eu)?
                            .0
                            .and_then(bspline_part);
                        base_surface.clone_from(&env.target.face(orig_face)?.surface);
                        face_sides |= u32::try_from(ii)
                            .ok()
                            .and_then(|ii| 1u32.checked_shl(ii))
                            .unwrap_or(0);
                    } else {
                        // no Original Face branch - curve is only connected to filletSurfaces
                        // use primaryEdgeuse to get (neighborFace,UVTrimCurve) pair
                        ps_curve = eu1::uv_trim_curve(env.pseudo.brep(), prim_eu)?
                            .0
                            .and_then(bspline_part);
                        let g = env
                            .pseudo
                            .fillet_edgeuse(prim_eu)?
                            .fillet_geom()
                            .ok_or_else(|| {
                                corner_input(
                                    OP_PATCH,
                                    CornerInput::EdgeUseWithoutFilletGeometry,
                                    Some(EntityRef::Edgeuse(prim_eu)),
                                    SM_ERR_NULL_POINTER,
                                )
                            })?;
                        base_surface = env.pseudo.geom(g)?.fillet_surface(None)?.cloned();
                    }
                }

                // add edge 3DCurve, NeighborSurface, NeighborSurface->UVTrimCurve, orients to ordered arrays
                ordered_uv.push(ps_curve);
                ordered_3d.push(env.pseudo.brep().edge(fe)?.curve.clone());
                ordered_edges.push(Some(fe));
                orients.push(OrientType::Same);
                ordered_surfs.push(base_surface);
            }

            // when building a 3 sided patch - add a degenerate curve to the Ordered arrays
            if let Some(fv) = fv_of_degenerate_curve {
                // make a temporary degenerate 3DCurve
                let pnt = env.pseudo.vertex_point(fv)?;
                let point_curve = BSplineCurve::create_point_curve(pnt)?;

                // when degenerate vertex classifies to a Face
                // and building g1 patches - give it a (surface,UVTrimCurve) pair
                let mut base_surface: Option<Surface> = None;
                let mut uv_point_curve: Option<BSplineCurve> = None;
                let rec = env.pseudo.fillet_vertex(fv)?;
                if let (Some(EntityRef::Face(face)), true) =
                    (rec.point_class_object(), self.extended_surface_patch)
                {
                    base_surface.clone_from(&env.target.face(face)?.surface);
                    let uv = rec.original_uv();
                    let pt = Point3::new(uv.x, uv.y, 0.0);
                    let mut c = BSplineCurve::create_point_curve(pt)?;
                    c.convert_to_2d()?;
                    uv_point_curve = Some(c);
                }

                // add degenerate curve to ordered boundary arrays
                ordered_uv.push(uv_point_curve);
                ordered_3d.push(Some(Curve::from(point_curve)));
                ordered_edges.push(None);
                orients.push(OrientType::Same);
                ordered_surfs.push(base_surface);
                total_edges += 1;
            }
            let _ = total_edges;

            // build the corner patch from the ordered array boundary information
            // CreateCornerBlend checks `cr3DCurves.GetSize() < 4 -> SM_ERR` before it
            // touches any curve (a null one is SM_ERR_NULL_POINTER afterwards).
            if ordered_3d.len() < 4 {
                return Err(patch_miss(
                    "nurbs::b_spline_surface_n_lib::p2::BSplineSurface::create_corner_blend",
                    CornerPatchMiss::TooFewBoundaryCurves {
                        curves: ordered_3d.len(),
                    },
                ));
            }
            let mut curves_3d = Vec::with_capacity(ordered_3d.len());
            for (c, fe) in ordered_3d.iter().zip(&ordered_edges) {
                // a corner edge without curve: a caller's, or one the analytic surface's
                // chamfer step deleted to recompute and left when its intersection failed
                // (WR-254); `fe` is `None` only for the degenerate side, which has its curve
                let c = c.as_ref().ok_or_else(|| {
                    corner_input(
                        OP_PATCH,
                        CornerInput::EdgeWithoutCurve,
                        fe.map(EntityRef::Edge),
                        SM_ERR_NULL_POINTER,
                    )
                })?;
                curves_3d.push(
                    bspline_part(c)
                        .ok_or_else(|| invalid(OP_PATCH, "boundary curve is not a B-spline"))?,
                );
            }
            let surfs: Vec<Option<BlendNeighbour<'_>>> = ordered_surfs
                .iter()
                .map(|s| s.as_ref().map(|surface| BlendNeighbour { surface }))
                .collect();
            let blends = BSplineSurface::create_corner_blend_on_faces(
                env.k,
                &curves_3d,
                &orients,
                &ordered_uv,
                &surfs,
                self.approx_tol_3d,
                self.tangency_tol_radians,
                !self.extended_surface_patch,
                face_sides,
            )?;

            // store New FilletSurface in m_vSurfaces
            let free_end = !self.extended_surface_patch
                && self
                    .blend
                    .is_some_and(super::super::blend_corner::BlendCorner::is_end);
            for blend in blends {
                let surface = Surface::from(blend);
                // A three-sided cap can have parallel parametric tangents at a corner.
                // When the full control net is planar, trim the same boundary on its
                // regular plane before computing pcurves for the cap.
                let plane = if free_end {
                    crate::sweep::skin_flat_walls::flat_spline_plane(env.k, &surface)
                } else {
                    None
                };
                self.surfaces.push(plane.unwrap_or(surface));
            }
        }

        // Create Face (and Edges and Verts) in m_pFilletBrep from m_vSurfaces with call m_pFilletBrep->MakeFaceWithCurves()
        match self.make_face_brep_with(env) {
            Ok(()) => {}
            Err(e) if e.is_unported_or_cancelled() => return Err(e),
            Err(
                e @ SolidError::InvalidInput {
                    reason: p1::NULL_DEREF,
                    ..
                },
            ) => return Err(e),
            Err(e) => {
                // when MakeFaceBrep failed - note the error
                (env.note_face_error)(self);
                // FILEXEC_CORNER_ERR(this, "Corner Face Creation Error"): SM_ERR, the face's
                // error kept as the cause
                return Err(Failure::new(
                    OP_PATCH,
                    BlendFailure::CornerPatchNotMade(CornerPatchMiss::FaceNotMade),
                )
                .caused_by(e)
                .into_error());
            }
        }

        // all done
        Ok(())
    }

    /// `SmFillet3x2MixedConvexityCorner::CreateCornerPatch`: joins the on-edge fillet
    /// edge's curve onto the on-extended-edge fillet edge's curve, merges the two edges
    /// (the on-edge edge and its corner vertex are deleted, the vertex's uses moved to
    /// the edge's other vertex), drops the joined curve onto the original face for the
    /// mate edge use's UV curve and builds the three-sided default patch.
    ///
    /// # Errors
    ///
    /// `SM_ERR` unless the corner has four fillet edges, for a corner vertex that is
    /// not `SM_FV_ON_VERTEX` or starts the on-extended-edge edge, or one not in the
    /// corner; `SM_ERR_NULL_POINTER` for a missing on-edge / on-extended-edge edge, a
    /// non-B-spline curve or a missing original face; those of `JoinWith`;
    /// [`SolidError::Unported`] (the drop onto a surface kind whose `DropCurve` needs
    /// unported code, see [`Surface::drop_curve`]).
    pub fn create_corner_patch_3x2(&mut self, env: &mut CornerEnv<'_>) -> Result<()> {
        env.with_patch_env(|env| self.create_corner_patch_3x2_with(env))
    }

    /// [`FilletCorner::create_corner_patch_3x2`] against any [`CornerPatchEnv`].
    ///
    /// # Errors
    /// As [`FilletCorner::create_corner_patch_3x2`].
    #[allow(clippy::too_many_lines)] // one upstream routine
    pub fn create_corner_patch_3x2_with(&mut self, env: &mut CornerPatchEnv<'_, '_>) -> Result<()> {
        // check state - 4 edges
        if self.edges.len() != 4 {
            // SM_DBG_WARN: Failed state check: 3x2 FilletCorner with other than 4 edges (the
            // topology makes four; the edge geometry step deletes a failed one in a global
            // merge)
            return Err(patch_miss(
                OP_3X2,
                CornerPatchMiss::MixedCornerNotFourEdges {
                    edges: self.edges.len(),
                },
            ));
        }

        // search for the onEdge and onExtended edges
        let mut fe_on_edge = None;
        let mut fe_on_extended_edge = None;
        let mut found_index = 0usize;
        for (ii, &fe) in self.edges.iter().enumerate() {
            match env.pseudo.fillet_edge(fe)?.fillet_edge_type() {
                FilletEdgeType::OnExtendEdge => fe_on_extended_edge = Some(fe),
                FilletEdgeType::OnEdge => {
                    // To be deleted later
                    found_index = ii;
                    fe_on_edge = Some(fe);
                }
                _ => {}
            }
        }

        // check state - must have onEdge and onExtendedEdge
        let at = self.vertex.map(EntityRef::Vertex);
        let fe_on_edge = fe_on_edge.ok_or_else(|| {
            corner_input(
                OP_3X2,
                CornerInput::MixedCornerWithoutOnEdgeEdge,
                at,
                SM_ERR_NULL_POINTER,
            )
        })?;
        let fe_on_extended_edge = fe_on_extended_edge.ok_or_else(|| {
            corner_input(
                OP_3X2,
                CornerInput::MixedCornerWithoutOnExtendedEdgeEdge,
                at,
                SM_ERR_NULL_POINTER,
            )
        })?;

        // get onEdge->Vertices
        let corner_v = edge::vertex(env.pseudo.brep(), fe_on_edge)?
            .ok_or_else(|| invalid(OP_3X2, "on-edge fillet edge without vertex"))?;
        let surviving_fv = edge::other_vertex(env.pseudo.brep(), fe_on_edge, Some(corner_v))?;

        // check state
        if env.pseudo.fillet_vertex(corner_v)?.fillet_vertex_type() != FilletVertexType::OnVertex
            || edge::vertex(env.pseudo.brep(), fe_on_extended_edge)? == Some(corner_v)
        {
            // Internal error, check corner topology
            return Err(corner_input(
                OP_3X2,
                CornerInput::MixedCornerEdgesDoNotMeet,
                Some(EntityRef::Vertex(corner_v)),
                SM_ERR,
            ));
        }

        // get onEdge and onExtended curves (SM_CAST_PTR(SmBSplineCurve, ..): the analytic
        // curves derived from SmBSplineCurve pass)
        let bspline_curve = |pseudo: &FilletBrep, e: EdgeId| -> Result<Curve> {
            let curve = pseudo.brep().edge(e)?.curve.as_ref().ok_or_else(|| {
                corner_input(
                    OP_3X2,
                    CornerInput::EdgeWithoutCurve,
                    Some(EntityRef::Edge(e)),
                    SM_ERR_NULL_POINTER,
                )
            })?;
            if !matches!(
                curve.kind(),
                CurveKind::BSpline(_)
                    | CurveKind::Line(_)
                    | CurveKind::Ellipse(_)
                    | CurveKind::Hyperbola(_)
                    | CurveKind::Parabola(_)
            ) {
                // (`SM_CAST_PTR` gives NULL, dereferenced: SM_ERR_NULL_POINTER)
                return Err(Failure::new(
                    OP_3X2,
                    BlendFailure::CornerPatchNotMade(CornerPatchMiss::CurveNotBSpline {
                        kind: curve.kind().name(),
                    }),
                )
                .at(EntityRef::Edge(e))
                .with_status(SM_ERR_NULL_POINTER)
                .into_error());
            }
            Ok(curve.clone())
        };
        let mut curve1 = bspline_curve(env.pseudo, fe_on_extended_edge)?;
        let mut curve2 = bspline_curve(env.pseudo, fe_on_edge)?;

        // Not upstream: the patch takes the joined curve's parameter as its own, so the pieces
        // meet at one speed
        match_speed_at_join(&curve1, &mut curve2)?;

        // join the 2 curves (JoinWith is virtual: SmLine and SmEllipse override it)
        join_with(&*env.k, &mut curve1, true, &mut curve2, false)?;
        // upstream joins the edges' curve objects in place: the edits go back into the
        // same objects, which keep their edge owners
        for (e, edited) in [(fe_on_extended_edge, curve1.clone()), (fe_on_edge, curve2)] {
            let slot = &mut env.pseudo.brep_mut().edge_mut(e)?.curve;
            match slot {
                Some(c) => c.assign_edited(edited),
                None => *slot = Some(edited),
            }
        }

        // Combine two edges
        self.edges.remove(found_index);
        let Some(idx) = self.vertices.iter().position(|&v| v == corner_v) else {
            return Err(corner_input(
                OP_3X2,
                CornerInput::MixedCornerVertexNotInCorner,
                Some(EntityRef::Vertex(corner_v)),
                SM_ERR,
            ));
        };
        self.vertices.remove(idx);

        env.pseudo.delete_fillet_edge(fe_on_edge)?;

        let surviving_fv = surviving_fv.ok_or_else(|| invalid(OP_3X2, "no surviving vertex"))?;
        for vu in env.pseudo.brep().vertex(corner_v)?.vertexuses.clone() {
            move_vertexuse(env.pseudo, vu, corner_v, surviving_fv)?;
        }

        env.pseudo.delete_fillet_vertex(corner_v)?;

        // Project pFEOnExtendedEdge onto original face
        let orig_face: FaceId = env
            .pseudo
            .fillet_edge(fe_on_extended_edge)?
            .original_face()
            // NER on a fillet edge without its original face
            .ok_or_else(|| no_original_face(OP_3X2, fe_on_extended_edge))?;
        let surface = env
            .target
            .face(orig_face)?
            .surface
            .as_ref()
            .ok_or_else(|| {
                Failure::new(OP_3X2, BlendFailure::FaceHasNoSurface)
                    .with_status(SM_ERR_NULL_POINTER)
                    .at(EntityRef::Face(orig_face))
                    .into_error()
            })?;
        // `pSurface->DropCurve(m_crContext, pSurface->GetNaturalUVDomain(), *pCurve1,
        // pCurve1->GetNaturalInterval(), m_dThisApproxTol3d, ..)` (virtual with the
        // defaults `bKeepAllDropCurves = TRUE`, no fail record): the `SmPlane`
        // override for a plane (with the surface's owner), the base body otherwise.
        let domain = surface.natural_uv_domain_with_nurb(env.k)?;
        let interval = curve1.natural_interval();
        // (the drop gives `SmBSplineCurve`s; for a plane a UV `SmLine` stays a line, as
        // upstream keeps the `SmLine` object behind the pointer, `SetUVCurve` stores it)
        let uv_curves: Vec<Curve> = surface
            .drop_curve::<NoObject>(
                &*env.k,
                &domain,
                &curve1,
                &interval,
                self.approx_tol_3d,
                true,
                None,
                true,
            )?
            .uv_curves;
        let curves = uv_curves.len();
        let Ok([new_ps_curve]) = <[Curve; 1]>::try_from(uv_curves) else {
            // Unknown problem
            return Err(patch_miss(
                OP_3X2,
                CornerPatchMiss::ExtendedEdgeDropNotOneCurve { curves },
            ));
        };
        let prim = primary_eu(env.pseudo, fe_on_extended_edge, OP_3X2)?;
        let mate_eu = eu1::mate(env.pseudo.brep(), prim)?.ok_or_else(|| no_mate(OP_3X2, prim))?;
        env.pseudo
            .set_edgeuse_uv_curve(mate_eu, Some(new_ps_curve), true, true)?;

        // Create a 3-sided corner patch
        self.create_corner_patch_default_with(env)
    }

    /// `SmFilletNx1Corner::CreateCornerPatch`: with three fillet edges an end patch
    /// from the extended side face (`CreateEndPatch`) or the default patch; otherwise
    /// nothing. Not upstream: a turned-back cap ([`FilletCorner::turned_back_cap`], four or
    /// five edges), and an end cap split at a support seam, take the end patch when the
    /// end face is extended and otherwise refuse (the default patch is three-sided).
    /// A cap across the cliff's tangent seam
    /// ([`FilletCorner::seam_cap`], #10876) takes the end patch too (its two faces), and
    /// fails when its end face is not extended: no other patch closes it.
    ///
    /// # Errors
    ///
    /// Those of the patch builders; [`SolidError::Unported`] (`CreateEndPatch`); a stage
    /// failure for a seam or wide cap whose end face is not extended.
    pub fn create_corner_patch_nx1(&mut self, env: &mut CornerEnv<'_>) -> Result<()> {
        self.cap_needs_its_end_patch()?;
        if self.edges.len() == 3 || (self.wide_cap() && self.extended_surface_patch) {
            if self.extended_surface_patch {
                self.create_end_patch(env)?;
            } else {
                self.create_corner_patch_default(env)?;
            }
        }
        // else SM_DBG_WARN: Unexpected SmFilletNx1Corner endFace construction case
        Ok(())
    }

    /// [`FilletCorner::create_corner_patch_nx1`] against any [`CornerPatchEnv`];
    /// `extended_surface` resolves the executive's extended surfaces and
    /// `note_end_face_error` notes a failed end face (`CreateEndPatch`).
    ///
    /// # Errors
    /// As [`FilletCorner::create_corner_patch_nx1`].
    pub fn create_corner_patch_nx1_with(
        &mut self,
        env: &mut CornerPatchEnv<'_, '_>,
        extended_surface: impl Fn(FaceId) -> Option<Surface>,
        note_end_face_error: &mut dyn FnMut(&FilletCorner),
    ) -> Result<()> {
        self.cap_needs_its_end_patch()?;
        if self.edges.len() == 3 || (self.wide_cap() && self.extended_surface_patch) {
            if self.extended_surface_patch {
                let mut end_env = CornerPatchEnv {
                    k: &mut *env.k,
                    target: env.target,
                    pseudo: &mut *env.pseudo,
                    solvers: env.solvers,
                    fillet: env.fillet.as_deref_mut(),
                    note_face_error: note_end_face_error,
                };
                self.create_end_patch_with(&mut end_env, extended_surface)?;
            } else {
                self.create_corner_patch_default_with(env)?;
            }
        }
        // else SM_DBG_WARN: Unexpected SmFilletNx1Corner endFace construction case
        Ok(())
    }

    /// `SmFilletNx2Corner::CreateCornerPatch`: with six fillet edges a small end patch
    /// over the last three first; then the three-sided default patch over the first
    /// three edges and vertices; the edges, vertices and end patch are put back.
    ///
    /// # Errors
    ///
    /// Those of the patch builders; [`SolidError::InvalidInput`] for more than three
    /// edges and no vertex (module docs).
    pub fn create_corner_patch_nx2(&mut self, env: &mut CornerEnv<'_>) -> Result<()> {
        let total_edges = self.edges.len();

        // The fork's (WR-644, tangency-labs/smlib@2223108): a mitre whose rails meet the
        // side edge at two places (`AdjustTopology`, `AdjustConcaveCornerTopology`): the
        // mitre's curve, then the three edges round the gap on the side face's
        // continuation, filled by a patch on that face's extended surface. The mitre needs
        // no patch of its own.
        if self.bevel_gap_patch {
            if total_edges != 4 {
                return Err(patch_miss(
                    OP_NX2_PATCH,
                    CornerPatchMiss::GapPatchNotFourEdges { edges: total_edges },
                ));
            }
            let all = self.edges.clone();
            self.edges.remove(0);
            let gap = self.create_end_patch(env);
            self.edges = all;
            return gap;
        }

        let mut first_three_edges: Vec<EdgeId> = Vec::new();
        let mut last_three_edges: Vec<EdgeId> = Vec::new();
        let mut last_two_verts: Vec<VertexId> = Vec::new();
        let mut end_patch: Option<Surface> = None;
        if total_edges > 3 {
            first_three_edges.extend(self.edges.iter().take(3).copied());
            last_three_edges.extend(self.edges.iter().skip(3).copied());

            if total_edges == 6 {
                // Use the last 3 edges to create a small patch
                self.edges.clone_from(&last_three_edges);
                // Create a small corner face
                self.create_end_patch(env)?;

                // Temporarily remove the small patch
                if self.surfaces.is_empty() {
                    return Err(invalid(OP_NX2_PATCH, "end patch built no surface"));
                }
                end_patch = Some(self.surfaces.remove(0));
                self.surfaces.clear();
            }

            self.edges.clone_from(&first_three_edges);

            // Temporarily remove the last two vertices
            if self.vertices.is_empty() {
                return Err(invalid(OP_NX2_PATCH, "unsigned vertex index wraps around"));
            }
            while self.vertices.len() > 3 {
                if let Some(v) = self.vertices.pop() {
                    last_two_verts.push(v);
                }
            }
        }

        // Create a 3-sided corner patch
        self.create_corner_patch_default(env)?;

        // Put the end patch back
        if let Some(p) = end_patch {
            self.surfaces.push(p);
        }

        if !last_three_edges.is_empty() {
            self.edges.extend(last_three_edges);
            self.vertices.extend(last_two_verts);
        }

        Ok(())
    }

    /// [`FilletCorner::create_corner_patch_nx2`] against any [`CornerPatchEnv`];
    /// `extended_surface` resolves the executive's extended surfaces and
    /// `note_end_face_error` notes a failed end face (`CreateEndPatch`).
    ///
    /// # Errors
    /// As [`FilletCorner::create_corner_patch_nx2`].
    pub fn create_corner_patch_nx2_with(
        &mut self,
        env: &mut CornerPatchEnv<'_, '_>,
        extended_surface: impl Fn(FaceId) -> Option<Surface>,
        note_end_face_error: &mut dyn FnMut(&FilletCorner),
    ) -> Result<()> {
        let total_edges = self.edges.len();

        // The fork's (WR-644): the gap's patch only, as in
        // [`FilletCorner::create_corner_patch_nx2`].
        if self.bevel_gap_patch {
            if total_edges != 4 {
                return Err(patch_miss(
                    OP_NX2_PATCH,
                    CornerPatchMiss::GapPatchNotFourEdges { edges: total_edges },
                ));
            }
            let all = self.edges.clone();
            self.edges.remove(0);
            let mut end_env = CornerPatchEnv {
                k: &mut *env.k,
                target: env.target,
                pseudo: &mut *env.pseudo,
                solvers: env.solvers,
                fillet: env.fillet.as_deref_mut(),
                note_face_error: note_end_face_error,
            };
            let gap = self.create_end_patch_with(&mut end_env, extended_surface);
            self.edges = all;
            return gap;
        }

        let mut first_three_edges: Vec<EdgeId> = Vec::new();
        let mut last_three_edges: Vec<EdgeId> = Vec::new();
        let mut last_two_verts: Vec<VertexId> = Vec::new();
        let mut end_patch: Option<Surface> = None;
        if total_edges > 3 {
            first_three_edges.extend(self.edges.iter().take(3).copied());
            last_three_edges.extend(self.edges.iter().skip(3).copied());

            if total_edges == 6 {
                // Use the last 3 edges to create a small patch
                self.edges.clone_from(&last_three_edges);
                // Create a small corner face
                let mut end_env = CornerPatchEnv {
                    k: &mut *env.k,
                    target: env.target,
                    pseudo: &mut *env.pseudo,
                    solvers: env.solvers,
                    fillet: env.fillet.as_deref_mut(),
                    note_face_error: note_end_face_error,
                };
                self.create_end_patch_with(&mut end_env, extended_surface)?;

                // Temporarily remove the small patch
                if self.surfaces.is_empty() {
                    return Err(invalid(OP_NX2_PATCH, "end patch built no surface"));
                }
                end_patch = Some(self.surfaces.remove(0));
                self.surfaces.clear();
            }

            self.edges.clone_from(&first_three_edges);

            // Temporarily remove the last two vertices
            if self.vertices.is_empty() {
                return Err(invalid(OP_NX2_PATCH, "unsigned vertex index wraps around"));
            }
            while self.vertices.len() > 3 {
                if let Some(v) = self.vertices.pop() {
                    last_two_verts.push(v);
                }
            }
        }

        // Create a 3-sided corner patch
        self.create_corner_patch_default_with(env)?;

        // Put the end patch back
        if let Some(p) = end_patch {
            self.surfaces.push(p);
        }

        if !last_three_edges.is_empty() {
            self.edges.extend(last_three_edges);
            self.vertices.extend(last_two_verts);
        }

        Ok(())
    }

    // ---- AdjustTopology --------------------------------------------------------------

    /// `AdjustTopology` (virtual): the Nx2 override and the convex (also the concave)
    /// `NxN` one; every other kind does nothing.
    ///
    /// # Errors
    ///
    /// Those of [`FilletCorner::adjust_topology_nx2`] and
    /// [`FilletCorner::adjust_topology_convex_nxn`].
    pub fn adjust_topology(&mut self, env: &mut CornerEnv<'_>) -> Result<()> {
        self.adjust_topology_with(
            env,
            Self::adjust_topology_nx2,
            Self::adjust_topology_convex_nxn,
        )
    }

    /// Dispatch topology adjustment using the caller's live derived-corner context.
    /// The inherited native base implementation needs no context and returns success.
    ///
    /// # Errors
    /// The selected concrete adjustment callback's errors.
    pub fn adjust_topology_with<C>(
        &mut self,
        context: &mut C,
        nx2: impl FnOnce(&mut Self, &mut C) -> Result<()>,
        nxn: impl FnOnce(&mut Self, &mut C) -> Result<()>,
    ) -> Result<()> {
        // the fork's SmBlendCorner::AdjustTopology: a Ball, a Setback, a Mixed corner, a Join,
        // an End or a Swept turn adjusts nothing (WR-697; 543d25a, 53c47b8); nor does the
        // chamfer event (WR-716: no patch to stretch)
        if self.blend.is_some_and(|blend| {
            blend.is_ball()
                || blend.is_setback()
                || blend.is_mixed()
                || blend.is_join()
                || blend.is_end()
                || blend.is_swept()
                || blend.is_chamfer()
                || blend.is_support_ball()
        }) {
            return Ok(());
        }
        // Not the fork's (#2349): a closed Turn's one rail crosses each side edge once, so
        // there is no gap at a side edge to adjust (the closed Nx1 corner it replaces
        // adjusted nothing either)
        if self.is_closed_turn() {
            return Ok(());
        }
        // Not the fork's: the Mitre turn that ends on its end face has each rail end at its
        // own side edge and its crease's end on the end face from its topology on, so no
        // rail end is split or moved
        if self.end_face_mitre.is_some() {
            return Ok(());
        }
        match self.kind {
            FilletCornerKind::NByTwo => nx2(self, context),
            FilletCornerKind::ConvexNByN | FilletCornerKind::ConcaveNByN => nxn(self, context),
            _ => Ok(()),
        }
    }

    /// `SmFilletNx2Corner::AdjustTopology`: where the rails of the two fillets meet the
    /// side edge at different points of a bevel corner, splits the
    /// `SM_FV_RAIL_X_EDGEUSE` vertex in two (the farther point stays on the side edge,
    /// a new `SM_FV_FILLET_X_FILLET` vertex goes on the side face) joined by new fillet
    /// edges.
    ///
    /// # Errors
    ///
    /// `SM_ERR` for more than four edges around the corner;
    /// [`SolidError::InvalidInput`] for an unset `m_pAllEUs`, a classification object
    /// that is not an edge use, a missing rail vertex use or side edge curve (upstream
    /// dereferences them); [`SolidError::Unported`] (module docs).
    pub fn adjust_topology_nx2(&mut self, env: &mut CornerEnv<'_>) -> Result<()> {
        self.adjust_topology_nx2_with(env)
    }

    /// [`FilletCorner::adjust_topology_nx2`] against any [`Nx2AdjustContext`] (the
    /// legacy [`CornerEnv`] or a live executive session).
    ///
    /// # Errors
    ///
    /// As [`FilletCorner::adjust_topology_nx2`], plus those of the context's
    /// concave-corner operation.
    #[allow(clippy::too_many_lines)] // one upstream routine
    pub fn adjust_topology_nx2_with(&mut self, env: &mut impl Nx2AdjustContext) -> Result<()> {
        // Can't do it if more than four total edges
        let all_eus = self
            .all_eus
            .as_ref()
            .ok_or_else(|| invalid(OP_TOPO, "m_pAllEUs is NULL"))?;
        if all_eus.len() > 4 {
            return Err(shape_not_built(OP_TOPO, CornerShape::MoreThanFourEdges));
        }

        // Check for mixed-convexity case: special routine for that.
        let num_vertex_edges = self.edges.len();
        if num_vertex_edges == 3 {
            // Mixed-convexity corners
            return env.adjust_concave_corner_topology(self);
        }

        let mut ii = 0usize;
        while ii < self.vertices.len() {
            let adjust_vert = *self
                .vertices
                .get(ii)
                .ok_or_else(|| invalid(OP_TOPO, "vertex index"))?;

            let (k, target, pseudo, _) = env.parts();
            // Check whether this is the vertex that corresponds to the
            // rail hitting the side edge
            if pseudo.fillet_vertex(adjust_vert)?.fillet_vertex_type()
                != FilletVertexType::RailXEdgeuse
            {
                ii += 1;
                continue;
            }

            let geoms = pseudo.vertex_fillet_geoms(adjust_vert)?;
            let [fillet_geom1, fillet_geom2] = geoms[..] else {
                ii += 1;
                continue; // maybe already adjusted...
            };
            let Some(EntityRef::Edgeuse(side_eu1)) =
                pseudo.fillet_vertex(adjust_vert)?.point_class_object()
            else {
                return Err(invalid(OP_TOPO, "classification object is not an edge use"));
            };
            let vu1 = pseudo
                .vu_at_rail_end(adjust_vert, Some(fillet_geom1), None, None)?
                .ok_or_else(|| invalid(OP_TOPO, "no rail vertex use"))?;
            let vu2 = pseudo
                .vu_at_rail_end(adjust_vert, Some(fillet_geom2), Some(vu1), None)?
                .ok_or_else(|| invalid(OP_TOPO, "no rail vertex use"))?;
            let edge_param1 = pseudo.fillet_vertexuse(vu1)?.tsect_pnt().curve_parameter;
            let edge_param2 = pseudo.fillet_vertexuse(vu2)?.tsect_pnt().curve_parameter;
            // Not upstream (#36241): when a seam's vertex splits the side edge, each rail
            // may have landed on a different piece of the seam chain; evaluate each rail's
            // parameter on the edge its vertex use recorded, and compare chain step first.
            let (side_eu_for_1, step1) = pseudo
                .fillet_vertexuse(vu1)?
                .side_edgeuse()
                .unwrap_or((side_eu1, 0));
            let (side_eu_for_2, step2) = match pseudo.fillet_vertexuse(vu2)?.side_edgeuse() {
                Some(pair) => pair,
                None => (side_eu1, 0),
            };
            let side_edge1 = eu1::edge(target, side_eu_for_1)?
                .ok_or_else(|| invalid(OP_TOPO, "side edge use without edge"))?;
            let side_edge2 = eu1::edge(target, side_eu_for_2)?
                .ok_or_else(|| invalid(OP_TOPO, "side edge use without edge"))?;
            let side_edge_curve1 = target
                .edge(side_edge1)?
                .curve
                .as_ref()
                .ok_or_else(|| invalid(OP_TOPO, "side edge without curve"))?;
            let side_edge_curve2 = target
                .edge(side_edge2)?
                .curve
                .as_ref()
                .ok_or_else(|| invalid(OP_TOPO, "side edge without curve"))?;

            // fork 66b02de passes these on (SER)
            let pnt1 = side_edge_curve1.evaluate_point(k, edge_param1)?;
            let pnt2 = side_edge_curve2.evaluate_point(k, edge_param2)?;

            let dist = pnt1.distance(pnt2);

            // A blending corner has no bevel to adjust: upstream checked it for the
            // big-radius case here and went on. The check went with the Join that replaced
            // the blending two-blend corner (the fork's smlib#113 fe980d7, #2400): the Turn
            // here never blends but at its 3-sided face, whose three edges took the concave
            // adjustment above.
            if self.blending {
                ii += 1;
                continue;
            }

            // SM_ASSERT(m_bBevel == TRUE); Bevel cases
            let (k, target, pseudo, this_id) = env.parts();

            // If rails hit side edge at same point, no adjustment is needed.
            if dist < self.approx_tol_3d {
                ii += 1;
                continue;
            }

            // The fork's (WR-644, tangency-labs/smlib@2223108): two rounds mitred at the
            // common face's concave corner whose rails meet the side edge at two places.
            // The larger round cut by the side face, and the smaller round's rail, run on
            // past the side edge onto the side face's continuation, where they meet the
            // mitre's curve: the gap is filled by a patch on the side face's extended
            // surface, as at a corner of mixed convexity whose rounds are swept, the
            // mitre's curve taking the place of the swept face (`CreateCornerPatch`).
            if self.all_eus.as_ref().map_or(0, Vec::len) == 3
                && p1::check_face_complimentary_corner_concavity(
                    k,
                    target,
                    self.vertex
                        .ok_or_else(|| invalid(OP_TOPO, "m_cpVertex is NULL"))?,
                    self.solver_eus
                        .as_ref()
                        .and_then(|eus| eus.first().copied())
                        .ok_or_else(|| invalid(OP_TOPO, "m_pSolverEUs[0] is NULL"))?,
                    self.solver_eus
                        .as_ref()
                        .and_then(|eus| eus.get(1).copied())
                        .ok_or_else(|| invalid(OP_TOPO, "m_pSolverEUs[1] is NULL"))?,
                    None,
                )?
            {
                env.adjust_concave_corner_topology(self)?;
                self.bevel_gap_patch = true;
                return Ok(());
            }

            self.topology_adjusted = true;

            let vert_pnt = target
                .vertex(
                    self.vertex
                        .ok_or_else(|| invalid(OP_TOPO, "m_cpVertex is NULL"))?,
                )?
                .point;
            let (
                side_face,
                vu_on_side_face,
                small_rad_geom,
                large_rad_geom,
                pnt_on_side_face,
                kept_eu,
            );
            let near1 = if step1 == step2 {
                pnt1.distance(vert_pnt) < pnt2.distance(vert_pnt)
            } else {
                step1 < step2
            };

            // We'll split this vertex and keep the farther point (along the edge)
            if near1 {
                set_vertex_point(pseudo, adjust_vert, pnt2)?;
                let rec = pseudo.fillet_vertex_mut(adjust_vert)?;
                rec.set_original_t_param(edge_param2);
                if side_edge2
                    != eu1::edge(target, side_eu1)?
                        .ok_or_else(|| invalid(OP_TOPO, "side edge use without edge"))?
                {
                    rec.set_point_class(
                        PointClassType::Edgeuse,
                        Some(EntityRef::Edgeuse(side_eu_for_2)),
                    );
                }

                side_face = eu1::face(target, side_eu_for_1)?;
                vu_on_side_face = vu1;
                small_rad_geom = fillet_geom1;
                large_rad_geom = fillet_geom2;
                pnt_on_side_face = pnt1;
                kept_eu = side_eu_for_2;
            } else {
                set_vertex_point(pseudo, adjust_vert, pnt1)?;
                let rec = pseudo.fillet_vertex_mut(adjust_vert)?;
                rec.set_original_t_param(edge_param1);
                if side_edge1
                    != eu1::edge(target, side_eu1)?
                        .ok_or_else(|| invalid(OP_TOPO, "side edge use without edge"))?
                {
                    rec.set_point_class(
                        PointClassType::Edgeuse,
                        Some(EntityRef::Edgeuse(side_eu_for_1)),
                    );
                }

                let eu2_on_face = if pseudo.fillet_vertexuse(vu2)?.side_edgeuse().is_some() {
                    side_eu_for_2
                } else {
                    eu1::radial(target, side_eu1)?
                        .ok_or_else(|| invalid(OP_TOPO, "side edge use without radial partner"))?
                };
                side_face = eu1::face(target, eu2_on_face)?;
                vu_on_side_face = vu2;
                small_rad_geom = fillet_geom2;
                large_rad_geom = fillet_geom1;
                pnt_on_side_face = pnt2;
                kept_eu = side_eu_for_1;
            }

            // The vert that is farther from the filleted vertex is now done.
            pseudo
                .fillet_vertex_mut(adjust_vert)?
                .set_status(FilStatus::Processed);

            // Not upstream (#14073): where the side edge is a tangent seam (a drafted wall
            // running on smoothly into its upright round), its faces tangent at the vertex
            // within the angle the classification took a Join's side edges by, the larger
            // round's rail crosses it onto a face that still touches the round there, so the
            // round's cut by that face leaves the kept point as a tangent end
            // (`docs/generic-blend.md` §3.1): the rib is built from it outward
            // (`tangent_end_rib`), never intersected into the touch.
            if let (Some(vertex), Some(&filleted), true) = (
                self.vertex,
                self.solver_eus.as_ref().and_then(|eus| eus.first()),
                self.join_tol_deg > 0.0,
            ) {
                let tangent = is_tangent_seam_at_vertex(
                    k,
                    target,
                    filleted,
                    side_eu1,
                    vertex,
                    self.join_tol_deg,
                )? && check_tangential_edgeuse_at_parameter(
                    k,
                    target,
                    kept_eu,
                    pseudo.fillet_vertex(adjust_vert)?.original_t_param(),
                    self.join_tol_deg,
                )?;
                pseudo
                    .fillet_vertex_mut(adjust_vert)?
                    .set_tangent_end(tangent);
            }

            let vert_on_side_edge = adjust_vert;

            // Create new fillet vertex on the 'side' face
            let vert_on_side_face = pseudo.brep_mut().add_vertex(pnt_on_side_face)?;
            let mut fv = FilletVertex::new(k, this_id);
            fv.set_point_class(PointClassType::Face, side_face.map(EntityRef::Face));
            fv.set_fillet_vertex_type(FilletVertexType::FilletXFillet);
            pseudo.insert_fillet_vertex(vert_on_side_face, fv);

            let mut insert_after = true;
            let mut index = ii + 1;
            let other_vert = if index < self.vertices.len() {
                *self
                    .vertices
                    .get(index)
                    .ok_or_else(|| invalid(OP_TOPO, "vertex index"))?
            } else {
                // Insert new vertex before i
                index -= 1;
                insert_after = false;
                *index
                    .checked_sub(1)
                    .and_then(|i| self.vertices.get(i))
                    .ok_or_else(|| invalid(OP_TOPO, "vertex index"))?
            };

            self.vertices.insert(index, vert_on_side_face);

            // Find the vertexuse of rail which is on the
            // 'side' face and reconnect it to the newly created vertex.
            move_vertexuse(
                pseudo,
                vu_on_side_face,
                vert_on_side_edge,
                vert_on_side_face,
            )?;

            // Recreate fillet edges
            let fillet_edge1 = if insert_after {
                pseudo.make_fillet_edge(
                    Some(vert_on_side_edge),
                    Some(vert_on_side_face),
                    this_id,
                )?
            } else {
                pseudo.make_fillet_edge(
                    Some(vert_on_side_face),
                    Some(vert_on_side_edge),
                    this_id,
                )?
            };
            pseudo
                .fillet_edge_mut(fillet_edge1)?
                .set_fillet_edge_type(FilletEdgeType::FilletXSideFace);

            let prim_eu = primary_eu(pseudo, fillet_edge1, OP_TOPO)?;
            pseudo.set_edgeuse_fillet_geom(prim_eu, Some(large_rad_geom))?;
            pseudo
                .fillet_edge_mut(fillet_edge1)?
                .set_original_face(side_face);

            let fillet_edge2 = if insert_after {
                pseudo.make_fillet_edge(Some(vert_on_side_face), Some(other_vert), this_id)?
            } else {
                pseudo.make_fillet_edge(Some(other_vert), Some(vert_on_side_face), this_id)?
            };
            pseudo
                .fillet_edge_mut(fillet_edge2)?
                .set_fillet_edge_type(FilletEdgeType::FilletXFillet);

            let prim_eu = primary_eu(pseudo, fillet_edge2, OP_TOPO)?;
            let mate_eu = eu1::mate(pseudo.brep(), prim_eu)?
                .ok_or_else(|| invalid(OP_TOPO, "new fillet edge use without mate"))?;

            pseudo.set_edgeuse_fillet_geom(prim_eu, Some(large_rad_geom))?;
            pseudo.set_edgeuse_fillet_geom(mate_eu, Some(small_rad_geom))?;

            // (lIndex >= 1: it is ii + 1, or ii >= 1 when it was decremented)
            let index = index
                .checked_sub(1)
                .ok_or_else(|| invalid(OP_TOPO, "edge index"))?;
            if index >= self.edges.len() {
                // m_vEdges[lIndex] past the array
                return Err(invalid(OP_TOPO, "edge index"));
            }
            let removed_edge = self.edges.remove(index);
            pseudo.delete_fillet_edge(removed_edge)?;

            if insert_after {
                self.edges.push(fillet_edge1);
                self.edges.push(fillet_edge2);
            } else {
                self.edges.push(fillet_edge2);
                self.edges.push(fillet_edge1);
            }
            ii += 1;
            // (the loop's own ii++)
            ii += 1;
        }

        // all done
        Ok(())
    }
}

/// Not upstream: rescales `next`'s parameter so that it starts at the speed `first` ends at;
/// neither curve's shape changes. A join shifts the second piece's parameter to follow on the
/// first's but keeps its scale. The two pieces of a 3x2 mixed corner's side edge come from
/// different places (the traced intersection of its extended faces, and the body's own edge),
/// so their speeds can differ twentyfold at the corner's vertex. A patch filled along a side
/// with such a jump has the faster piece in a sliver of its domain, and its control net folds
/// back on itself there. Two ellipses are left alone (their own join makes one of them), and
/// so is a piece without a speed at the join.
///
/// # Errors
/// Those of the evaluations.
fn match_speed_at_join(first: &Curve, next: &mut Curve) -> Result<()> {
    let CurveKind::BSpline(first) = first.kind() else {
        return Ok(());
    };
    if let Some(net) = bspline_part(next) {
        *next = Curve::from(net);
    }
    let CurveKind::BSpline(next) = next.kind_mut() else {
        return Ok(());
    };
    let speed = |c: &BSplineCurve, t: f64, from_left: bool| -> Result<f64> {
        let at = c.evaluate(t, 1, from_left, false)?;
        Ok(at.get(1).map_or(0.0, |d| d.length()))
    };
    let span = next.natural_interval();
    let ends_at = speed(first, first.natural_interval().max(), true)?;
    let starts_at = speed(next, span.min(), false)?;
    let length = span.length() * (starts_at / ends_at);
    let end = span.min() + length;
    // Far from zero a short length can round away: `end` is then the start itself.
    if end.is_finite() && length > crate::math::EFF_ZERO && end > span.min() {
        next.scale_knot_vector(span.min(), end)?;
    }
    Ok(())
}

/// `SmBSplineCurve::JoinWith` (virtual) on an edge's curve: the `SmLine` and `SmEllipse`
/// overrides for those kinds, the B-spline join on the `SmBSplineCurve` part otherwise
/// (shared with unit `blend.fillet_removal`).
pub(crate) fn join_with(
    k: &Kernel,
    this: &mut Curve,
    this_at_end: bool,
    other: &mut Curve,
    other_at_end: bool,
) -> Result<()> {
    join_with_gap(k, this, this_at_end, other, other_at_end, None)
}

/// [`join_with`] with `JoinWith`'s optional `pGapTolerance` (`None`: the curves'
/// default).
pub(crate) fn join_with_gap(
    k: &Kernel,
    this: &mut Curve,
    this_at_end: bool,
    other: &mut Curve,
    other_at_end: bool,
    gap_tolerance: Option<f64>,
) -> Result<()> {
    let owner = this.owner();
    match this.kind_mut() {
        CurveKind::Line(l) => l.join_with(
            u64::from(this_at_end),
            other,
            u64::from(other_at_end),
            gap_tolerance,
        ),
        CurveKind::Ellipse(e) => e.join_with(
            k,
            u64::from(this_at_end),
            other,
            u64::from(other_at_end),
            gap_tolerance,
            owner,
        ),
        kind => {
            // (`SM_CAST_PTR` gives NULL, dereferenced: SM_ERR_NULL_POINTER; the join is
            // shared with fillet removal, so its cause is not the corner's)
            let not_bspline = |kind: &'static str| {
                SolidError::blend(OP_JOIN, BlendFailure::JoinCurveNotBSpline { kind })
            };
            let this_name = kind.name();
            let other_name = other.kind().name();
            let this_base = bspline_part_mut(kind).ok_or_else(|| not_bspline(this_name))?;
            let other_base =
                bspline_part_mut(other.kind_mut()).ok_or_else(|| not_bspline(other_name))?;
            this_base.join_with(k, this_at_end, other_base, other_at_end, gap_tolerance)
        }
    }
}

/// The `SmBSplineCurve` part of a curve, mutable (mirrors [`bspline_part`]).
fn bspline_part_mut(kind: &mut CurveKind) -> Option<&mut BSplineCurve> {
    match kind {
        CurveKind::BSpline(c) => Some(c),
        CurveKind::Line(c) => Some(&mut c.base),
        CurveKind::Ellipse(c) => Some(c.base_mut()),
        CurveKind::Hyperbola(c) => Some(c.base_mut()),
        CurveKind::Parabola(c) => Some(c.base_mut()),
        _ => None,
    }
}

/// Not upstream (#10876): the reason [`FilletCorner::create`] refuses a corner of four edges
/// where a convex and a concave blend meet, other than the Mixed corner (one continuing
/// the other across a tangent seam).
pub const MIXED_CORNER_OF_FOUR_EDGES: &str = "a convex and a concave round meeting at a \
    vertex of four edges are not supported unless one continues the other across a tangent \
    seam: they lie on opposite sides of their faces there and have no crossing to mitre on, \
    at any size (#10876)";

/// The reason of the [`SolidError::Unsupported`] that [`FilletCorner::create`] returns
/// (WR-710, #2256) for a
/// corner of two filleted edges of differing convexity whose rails cross before the
/// corner (see [`FilletCorner::create`]).
pub const MIXED_CORNER_RAILS_CROSS: &str =
    "a corner whose edges differ in convexity, where the rails cross, is not supported (#2256)";

/// Not upstream (SolidCraft #23136, #35737): whether the faces at `vertex` are planes,
/// a face that both `edge1` and `edge2` bound (their common face) left out of the test.
///
/// # Errors
/// Those of the topology reads.
fn faces_off_the_common_one_are_planes(
    b: &Brep,
    vertex: VertexId,
    edge1: EdgeId,
    edge2: EdgeId,
) -> Result<bool> {
    let of1 = edge::faces(b, edge1, None)?;
    let of2 = edge::faces(b, edge2, None)?;
    for face in vertex_of::faces(b, vertex)? {
        if of1.contains(&face) && of2.contains(&face) {
            continue;
        }
        let surface = b.face(face)?.surface.as_ref();
        if !surface.is_some_and(|s| matches!(s.kind(), SurfaceKind::Plane(_))) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Not upstream (SolidCraft #35737): whether the edge at the corner that is not filleted (the
/// one of `all_eus` not among `solver_eus`) is a line along its whole length, by
/// [`Curve::is_linear`]: a straight spline is one whatever its speed.
///
/// # Errors
/// Those of the topology reads and of the curve's line test.
fn sharp_edge_is_a_line(
    k: &Kernel,
    b: &Brep,
    solver_eus: &[EdgeuseId],
    all_eus: &[EdgeuseId],
) -> Result<bool> {
    let Some(&sharp) = all_eus.iter().find(|eu| !solver_eus.contains(eu)) else {
        return Ok(false);
    };
    let Some(e) = eu1::edge(b, sharp)? else {
        return Ok(false);
    };
    match edge::curve(b, e)? {
        Some(curve) => Ok(curve.is_linear(k, CURVE_TOL, false)?.linear),
        None => Ok(false),
    }
}

/// Not upstream (WR-710): whether the filleted edges `edge1` and `edge2` of a 3x2
/// mixed-convexity corner leave `vertex` along one tangent, within `ang_tol_deg`
/// degrees and in the same sense. Their common face then closes to a cusp at the
/// vertex (its corner angle between them is zero), so the two rails, each set the
/// blend's size into that face, cross each other before they reach the corner: the
/// convex blend's rail runs past the concave edge and the concave blend's rail past the
/// convex edge. (Two edges of one tangent leaving the vertex in opposite senses, an
/// edge running on smoothly into the other, are not this case.) `false` for one edge
/// given twice (two filleted uses of the same edge), a closed edge, a tangent that
/// cannot be evaluated or one shorter than `SM_EFF_ZERO`.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for an edge without a curve.
fn mixed_corner_rails_cross(
    k: &Kernel,
    b: &Brep,
    vertex: VertexId,
    edge1: EdgeId,
    edge2: EdgeId,
    ang_tol_deg: f64,
) -> Result<bool> {
    if edge1 == edge2 {
        return Ok(false); // two uses of one edge, not two edges
    }
    // the tangent of `e` at `vertex`, pointing away from it
    let leaving = |e: EdgeId| -> Result<Option<Vec3>> {
        let start = edge::start_vertex(b, e)? == Some(vertex);
        let end = edge::end_vertex(b, e)? == Some(vertex);
        if start == end {
            return Ok(None); // closed at the vertex, or not on it
        }
        let curve =
            edge::curve(b, e)?.ok_or_else(|| invalid(OP_CREATE, "filleted edge without curve"))?;
        let interval = edge::interval(b, e)?;
        let t = if start {
            interval.min()
        } else {
            interval.max()
        };
        let pv = ignored(curve.evaluate(k, t, 1, true, true))?;
        let Some(&[_, d, ..]) = pv.as_deref() else {
            return Ok(None);
        };
        if d.length_squared() <= crate::math::EFF_ZERO * crate::math::EFF_ZERO {
            return Ok(None);
        }
        Ok(Some(if start { d } else { -d }))
    };
    let (Some(d1), Some(d2)) = (leaving(edge1)?, leaving(edge2)?) else {
        return Ok(false);
    };
    let ang = ignored(d1.angle_between(d2))?;
    Ok(ang.is_some_and(|a| rad_to_deg(a) < ang_tol_deg))
}

/// Not upstream: whether two of the filleted edges at `vertex`, one convex and one concave,
/// bound one face there and leave the vertex along one tangent within `ang_tol_deg` degrees, so
/// that face closes to a point between two rails that cross (as [`mixed_corner_rails_cross`]
/// has it for the two edges of a 3x2 corner). An edge closed at the vertex leaves it twice.
///
/// # Errors
///
/// Those of the convexity tests, the topology reads and the curves' evaluations.
fn rails_cross_beside_a_closing_face(
    k: &Kernel,
    b: &mut Brep,
    vertex: VertexId,
    solver_eus: &[EdgeuseId],
    ang_tol_deg: f64,
) -> Result<bool> {
    let along = crate::math::det::cos(ang_tol_deg.to_radians());
    let mut blended = Vec::new();
    for &eu in solver_eus {
        let e = eu1::edge(b, eu)?.ok_or_else(|| invalid(OP_CREATE, "edge use without edge"))?;
        let concave = crate::blend::fillet_solver::p5::is_concave_edge(k, b, e)?;
        let ends = crate::blend::foot_touching_rim::leaving_ends(k, b, e, vertex)?;
        blended.push((concave, edge::faces(b, e, None)?, ends));
    }
    Ok(blended
        .iter()
        .enumerate()
        .any(|(i, (concave0, faces0, ends0))| {
            blended.iter().skip(i + 1).any(|(concave1, faces1, ends1)| {
                concave0 != concave1
                    && faces0.iter().any(|f| faces1.contains(f))
                    && ends0
                        .iter()
                        .any(|d0| ends1.iter().any(|d1| d0.dot(*d1) > along))
            })
        }))
}

/// An endpoint tangent for the face-closing test: an unevaluable tangent cannot match,
/// but cancellation stops the walk.
fn face_closing_tangent(
    evaluated: Result<crate::topology::edgeuse::p3::NormalizedEval>,
) -> Result<Option<Vec3>> {
    match evaluated {
        Ok(e) => Ok(e
            .first_deriv
            .filter(|d| d.length_squared() > crate::math::EFF_ZERO * crate::math::EFF_ZERO)),
        Err(e) if e.is_cancelled() => Err(e),
        Err(_) => Ok(None),
    }
}

/// Not upstream (#16404): whether a face around the vertex closes to a cusp between a blended
/// edge and an edge of the other convexity not blended there: in some face's loop the two edges
/// leave the vertex along one tangent, within `tangency_tol_radians` and in the same sense, so
/// the face's corner angle between them is zero (a boss's concave base circle tangent to the
/// convex rim of the face it stands on). The blend's contact line on that face is squeezed
/// between the two edges, and past the other edge it would have to roll on the far side of the
/// faces, which a blend cannot cross to (as a tangent chain does not run on into an edge of the
/// other convexity): no blend of any size fits. Where both are convex or both concave the blend
/// may run over the other edge, so that is not this case; nor are two edges that run on into
/// each other (opposite senses), two uses of one edge, a pair neither blended, an edge not
/// blended whose faces are tangent (no convexity), and a tangent that cannot be evaluated or is
/// shorter than `SM_EFF_ZERO`.
///
/// A pair both blended and of one convexity closes the face to a cusp too: the two blends'
/// contact lines on that face are each set back from their own edge, and between two edges
/// leaving the vertex along one tangent the face has no width for either near it (a tangent
/// chain from a hole's rim on to the bottom edge the hole wall touches, #1390). A pair both
/// blended and of the two convexities is the mixed-convexity corner, with its own refusal.
///
/// Convexity is the blend's own ([`crate::blend::fillet_solver::p5::is_concave_edge`]). The walk
/// is [`FilletCorner::create_noting_roll_overs`]': each step is one face's corner at the vertex,
/// the edge use leaving it and its clockwise neighbour arriving at it. `solver_eus`: the
/// blended edge uses at the vertex, the first leaving it.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a walk that does not close or an edge use without a
/// neighbour, radial partner or edge; [`SolidError::Cancelled`] from endpoint evaluation;
/// those of the tangency and convexity tests.
pub fn face_closes_to_a_point(
    k: &Kernel,
    b: &mut Brep,
    solver_eus: &[EdgeuseId],
    tangency_tol_radians: f64,
) -> Result<bool> {
    let Some(&start_eu) = solver_eus.first() else {
        return Ok(false);
    };
    let tan_tol_deg = rad_to_deg(tangency_tol_radians);
    let is_concave_edge = crate::blend::fillet_solver::p5::is_concave_edge;
    let edge_of = |b: &Brep, eu: EdgeuseId| -> Result<EdgeId> {
        eu1::edge(b, eu)?.ok_or_else(|| invalid(OP_CREATE, "edge use without edge"))
    };
    let blended = solver_eus
        .iter()
        .map(|&eu| edge_of(b, eu))
        .collect::<Result<Vec<_>>>()?;
    // the edge use's tangent at its start (`at` 0) or end (`at` 1), along its own sense
    let tangent = |b: &Brep, eu: EdgeuseId, at: f64| -> Result<Option<Vec3>> {
        face_closing_tangent(crate::topology::edgeuse::p3::normalized_evaluate_read_only(
            k, b, eu, at, false, true,
        ))
    };
    let mut eu = start_eu;
    let mut steps = 0usize;
    let max_steps = b.edgeuses().len();
    loop {
        steps += 1;
        if steps > max_steps.saturating_add(1) {
            return Err(invalid(OP_CREATE, "walk around the vertex does not close"));
        }
        let leaving = eu;
        let arriving = eu1::cw_edgeuse(b, leaving)?
            .ok_or_else(|| invalid(OP_CREATE, "edge use without clockwise neighbour"))?;
        let (e0, e1) = (edge_of(b, leaving)?, edge_of(b, arriving)?);
        let (blended0, blended1) = (blended.contains(&e0), blended.contains(&e1));
        let both = blended0 && blended1;
        if e0 != e1 && (blended0 || blended1) {
            // both pointing away from the vertex
            let cusp = match (tangent(b, leaving, 0.0)?, tangent(b, arriving, 1.0)?) {
                (Some(d0), Some(d1)) => {
                    ignored(d0.angle_between(-d1))?.is_some_and(|a| a < tangency_tol_radians)
                }
                _ => false,
            };
            let closes = if !cusp {
                false
            } else if both {
                // two blended edges of one convexity; of two, the mixed corner
                is_concave_edge(k, b, e0)? == is_concave_edge(k, b, e1)?
            } else {
                // the edge not blended there: a smooth one (its faces tangent) has no convexity
                let other = if blended0 { arriving } else { leaving };
                !eu2::is_tangent_sector(k, b, other, tan_tol_deg, false, false)?
                    && is_concave_edge(k, b, e0)? != is_concave_edge(k, b, e1)?
            };
            if closes {
                return Ok(true);
            }
        }
        eu = eu1::radial(b, arriving)?
            .ok_or_else(|| invalid(OP_CREATE, "edge use without radial partner"))?;
        if eu == start_eu {
            return Ok(false);
        }
    }
}

/// Not upstream (T-5710): where [`face_closes_to_a_point`] finds a face closing to a cusp at
/// `vertex` between two edges leaving it along one tangent, whether the faces across those
/// two edges (the walls on either side of the closing face) themselves meet along another edge
/// through the vertex: two walls touching along a line (a rib's end face tangent to a boss's
/// cylinder along a ruling), which pinch the face between them to nothing there. With them, the
/// widest the closing face is beside the blend: from the far end of the shorter of the two
/// edges (the nearer of their far ends to the other edge) to the other edge.
/// meet along an edge through the vertex (a face that narrows to a point between two edges
/// whose walls part).
///
/// # Errors
///
/// As [`face_closes_to_a_point`]; those of the closest-point solves.
pub fn walls_touch_beside_closing_face(
    k: &Kernel,
    b: &mut Brep,
    vertex: VertexId,
    solver_eus: &[EdgeuseId],
    tangency_tol_radians: f64,
) -> Result<Option<f64>> {
    let Some(&start_eu) = solver_eus.first() else {
        return Ok(None);
    };
    let tan_tol_deg = rad_to_deg(tangency_tol_radians);
    let is_concave_edge = crate::blend::fillet_solver::p5::is_concave_edge;
    let edge_of = |b: &Brep, eu: EdgeuseId| -> Result<EdgeId> {
        eu1::edge(b, eu)?.ok_or_else(|| invalid(OP_CREATE, "edge use without edge"))
    };
    let face_of = |b: &Brep, eu: EdgeuseId| -> Result<Option<FaceId>> { eu1::face(b, eu) };
    let blended = solver_eus
        .iter()
        .map(|&eu| edge_of(b, eu))
        .collect::<Result<Vec<_>>>()?;
    let tangent = |b: &Brep, eu: EdgeuseId, at: f64| -> Result<Option<Vec3>> {
        face_closing_tangent(crate::topology::edgeuse::p3::normalized_evaluate_read_only(
            k, b, eu, at, false, true,
        ))
    };
    let mut eu = start_eu;
    let mut steps = 0usize;
    let max_steps = b.edgeuses().len();
    loop {
        steps += 1;
        if steps > max_steps.saturating_add(1) {
            return Err(invalid(OP_CREATE, "walk around the vertex does not close"));
        }
        let leaving = eu;
        let arriving = eu1::cw_edgeuse(b, leaving)?
            .ok_or_else(|| invalid(OP_CREATE, "edge use without clockwise neighbour"))?;
        let (e0, e1) = (edge_of(b, leaving)?, edge_of(b, arriving)?);
        let (blended0, blended1) = (blended.contains(&e0), blended.contains(&e1));
        if e0 != e1 && (blended0 || blended1) {
            let cusp = match (tangent(b, leaving, 0.0)?, tangent(b, arriving, 1.0)?) {
                (Some(d0), Some(d1)) => {
                    ignored(d0.angle_between(-d1))?.is_some_and(|a| a < tangency_tol_radians)
                }
                _ => false,
            };
            let closes = if !cusp {
                false
            } else if blended0 && blended1 {
                is_concave_edge(k, b, e0)? == is_concave_edge(k, b, e1)?
            } else {
                let other = if blended0 { arriving } else { leaving };
                !eu2::is_tangent_sector(k, b, other, tan_tol_deg, false, false)?
                    && is_concave_edge(k, b, e0)? != is_concave_edge(k, b, e1)?
            };
            if closes {
                // the walls: the faces across the two edges from the closing face
                let across = |b: &Brep, eu: EdgeuseId| -> Result<Option<FaceId>> {
                    match eu1::radial(b, eu)? {
                        Some(r) => face_of(b, r),
                        None => Ok(None),
                    }
                };
                let (Some(wall0), Some(wall1)) = (across(b, leaving)?, across(b, arriving)?) else {
                    return Ok(None);
                };
                if wall0 == wall1 {
                    return Ok(None);
                }
                // the walls touch along another edge through the vertex: one they share, or an
                // edge of one whose middle lies on the other (a boolean may leave the touch as two
                // coincident edges, the boss's seam and the line splitting the rib's end), and
                // they are tangent there (their normals parallel at its middle). Walls that cross
                // along a sharp edge are not touching: they keep the plain refusal.
                let mut touch = false;
                for x in vertex_of::edges(b, vertex, None)? {
                    if x == e0 || x == e1 {
                        continue;
                    }
                    let on = edge::faces(b, x, None)?;
                    let (on0, on1) = (on.contains(&wall0), on.contains(&wall1));
                    let meets = (on0 && on1)
                        || ((on0 || on1)
                            && edge_middle_on_face(k, b, x, if on0 { wall1 } else { wall0 })?);
                    if meets
                        && walls_tangent_at_middle(k, b, x, [wall0, wall1], tangency_tol_radians)?
                    {
                        touch = true;
                        break;
                    }
                }
                if !touch {
                    return Ok(None);
                }
                // the closing face's width beside the blend: at the far end of the shorter of the
                // two edges, the nearer of their far ends to the other edge (the far end of the
                // longer one lies beyond the face's width there)
                let mut widest = f64::INFINITY;
                for (near, far_from) in [(e0, e1), (e1, e0)] {
                    let Some(end) = edge::other_vertex(b, near, Some(vertex))? else {
                        continue;
                    };
                    // a closed edge (a circle whose seam is the vertex) ends where it starts: its far
                    // end is no width
                    if end == vertex {
                        continue;
                    }
                    let p = vertex_of::point(b, end)?;
                    if let Some(c) = crate::query::edge::closest_point(k, b, far_from, p)? {
                        if c.distance.is_finite() {
                            widest = widest.min(c.distance);
                        }
                    }
                }
                return Ok((widest > 0.0 && widest.is_finite()).then_some(widest));
            }
        }
        eu = eu1::radial(b, arriving)?
            .ok_or_else(|| invalid(OP_CREATE, "edge use without radial partner"))?;
        if eu == start_eu {
            return Ok(None);
        }
    }
}

/// Whether faces `walls` are tangent at the middle of edge `e` (on both): their unit normals there
/// are parallel or opposite within `tangency_tol_radians`. `false` where a normal cannot be read
/// (a pole).
///
/// # Errors
///
/// Those of the evaluation and the curvature reads.
fn walls_tangent_at_middle(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    walls: [FaceId; 2],
    tangency_tol_radians: f64,
) -> Result<bool> {
    let Some(curve) = edge::evaluation_curve(b, e)? else {
        return Ok(false);
    };
    let middle = curve.evaluate_point(k, b.edge(e)?.interval.evaluate(0.5))?;
    let mut normals = Vec::new();
    for f in walls {
        let Some(p) = crate::query::continuity::principal_curvatures(k, b, f, middle)? else {
            return Ok(false);
        };
        normals.push(p.normal);
    }
    let [n0, n1] = normals.as_slice() else {
        return Ok(false);
    };
    let sine = n0.cross(*n1).length() / (n0.length() * n1.length());
    Ok(sine.is_finite() && sine <= crate::math::det::sin(tangency_tol_radians))
}

/// Whether the middle of edge `e` lies on face `f` (on it, its edges or vertices, within the
/// face's zone tolerance): for [`walls_touch_beside_closing_face`].
///
/// # Errors
///
/// Those of the evaluation and the point classification.
fn edge_middle_on_face(k: &Kernel, b: &mut Brep, e: EdgeId, f: FaceId) -> Result<bool> {
    use crate::intersect::point_class::PointClassification;
    use crate::query::face::p1::{point_3d_classify, Point3dClassifyOptions};
    let Some(curve) = edge::evaluation_curve(b, e)? else {
        return Ok(false);
    };
    let middle = curve.evaluate_point(k, b.edge(e)?.interval.evaluate(0.5))?;
    let zone = crate::geom::tol::zone_tol3d(k, b.face(f)?.tolerance);
    let mut class = PointClassification::new(zone);
    point_3d_classify(
        k,
        b,
        f,
        middle,
        zone,
        true,
        &mut class,
        Point3dClassifyOptions::default(),
    )?;
    Ok(matches!(
        class.point_class(),
        PointClassType::Face | PointClassType::Edge | PointClassType::Vertex
    ))
}

/// Whether the two blends of `solver_eus` at `vertex` continue each other (G1 within
/// `ang_tol_deg`) and run, each rail read on the face it rolled onto where its solver rolled
/// over (`FilletSolver::rolled_faces`), on the same two faces, one of them rolled. Other than
/// two blended edge uses: `false`.
///
/// # Errors
/// Those of the solver lookups, the rail and topology queries and the continuity test.
fn rolled_onto_one_pair<'s>(
    k: &Kernel,
    b: &Brep,
    vertex: VertexId,
    solver_eus: &[EdgeuseId],
    solver_of: &impl Fn(EdgeuseId) -> Result<&'s FilletSolver>,
    ang_tol_deg: f64,
) -> Result<bool> {
    let &[eu_a, eu_b] = solver_eus else {
        return Ok(false);
    };
    let mut pairs = [[None; 2]; 2];
    let mut rolled = false;
    for (pair, &eu) in pairs.iter_mut().zip([eu_a, eu_b].iter()) {
        let solver = solver_of(eu)?;
        // only the pieces of an edge split at a tangent seam meet so
        // (`FilletSolver::seam_split`); every other corner is classified as before
        if !solver.seam_split {
            return Ok(false);
        }
        for (rail, slot) in pair.iter_mut().enumerate() {
            let own = match solver.edgeuse(rail)? {
                Some(rail_eu) => eu1::face(b, rail_eu)?,
                None => None,
            };
            let onto = solver.rolled_faces.get(rail).copied().flatten();
            if onto.is_some() && solver.rolled_edges.get(rail).is_some_and(Option::is_none) {
                rolled = true;
                *slot = onto;
            } else {
                *slot = own;
            }
        }
        pair.sort();
    }
    let [first, second] = pairs;
    if !rolled || first != second || first.iter().any(Option::is_none) {
        return Ok(false);
    }
    let (Some(e1), Some(e2)) = (eu1::edge(b, eu_a)?, eu1::edge(b, eu_b)?) else {
        return Ok(false);
    };
    test_g1_continuity(k, b, vertex, e1, e2, ang_tol_deg)
}

/// `sm_TestG1Continuity` (unit `blend.fillet_corner_p1`).
fn test_g1_continuity(
    k: &Kernel,
    b: &Brep,
    vertex: VertexId,
    edge1: EdgeId,
    edge2: EdgeId,
    ang_tol_deg: f64,
) -> Result<bool> {
    Ok(p1::test_g1_continuity(k, b, Some(vertex), Some(edge1), Some(edge2), ang_tol_deg)?.0)
}

/// Not upstream (#31207): whether two blended edges at `vertex` both shrink to it (#16654's Turn),
/// though their faces are split there by edges not blended: each blend's faces are tangent at
/// the vertex (`SmFilletNx1Corner::CheckNx1Degeneracy` of each), and every other edge of the
/// ring is smooth (its two faces tangent along it, within `tol_deg`: a periodic face's seam, one
/// surface cut in pieces). On each side the blends' rails then run on one smooth surface to the
/// vertex itself, where they meet. A binormal that cannot be evaluated is not such a vertex.
///
/// # Errors
///
/// [`SolidError::InvalidInput`] for a ring edge use without an edge, and those of the
/// degeneracy and tangency tests' guards.
fn pinched_across_smooth_edges(
    k: &Kernel,
    b: &mut Brep,
    vertex: VertexId,
    blended: [EdgeuseId; 2],
    all_eus: &[EdgeuseId],
    tol_deg: f64,
) -> Result<bool> {
    let edge_of = |b: &Brep, eu: EdgeuseId| -> Result<EdgeId> {
        eu1::edge(b, eu)?.ok_or_else(|| invalid(OP_CREATE, "edge use without edge"))
    };
    let blended_edges = [edge_of(b, blended[0])?, edge_of(b, blended[1])?];
    for &eu in all_eus {
        let e = edge_of(b, eu)?;
        if !blended_edges.contains(&e) && !edge::is_tangent_edge(k, b, e, tol_deg, false)? {
            return Ok(false);
        }
    }
    let normal_tol_deg = tol_deg.min(crate::geom::tol::ANG_TOL_DEG);
    for eu in blended {
        if !p1::check_nx1_degeneracy_status_tol(k, b, vertex, eu, normal_tol_deg)?.unwrap_or(false)
        {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Whether the faces on both sides of every edge at `vertex` are tangent to each other there,
/// so that two blends of constant offsets shrink to it whatever edges stand between them
/// (#37786). An edge whose faces' normals cannot be read is not taken as tangent.
fn pinched_among_tangent_faces(
    k: &Kernel,
    b: &mut Brep,
    vertex: VertexId,
    all_eus: &[EdgeuseId],
    tol_deg: f64,
) -> Result<bool> {
    let normal_tol_deg = tol_deg.min(crate::geom::tol::ANG_TOL_DEG);
    for &eu in all_eus {
        if !p1::check_nx1_degeneracy_status_tol(k, b, vertex, eu, normal_tol_deg)?.unwrap_or(false)
        {
            return Ok(false);
        }
    }
    Ok(true)
}

/// `SmFilletNx1Corner::CheckNx1Degeneracy` as `Create` tests it
/// (`if (CheckNx1Degeneracy(...))`): the routine returns an `SmBoolean`, and on an
/// evaluation failure its `SER` returns the status through it, which is nonzero, so any
/// failure selects the degenerate corner, whichever Rust error variant carries the
/// native status (an `Upstream` code, or the `InvalidInput` an evaluator reports for a
/// degenerate input, as `SmOffsetCurve::Evaluate`'s zero binormal). Only an unported
/// callee stays an error (the case is deferred).
fn check_nx1_degeneracy(k: &Kernel, b: &mut Brep, vertex: VertexId, eu: EdgeuseId) -> Result<bool> {
    // the status a failed side binormal evaluation returns through the SmBoolean is
    // nonzero (true); the guards (a null dereference, a dangling id, an unported callee)
    // stay errors. The fork (tangency-labs/smlib 66b02de) keeps this.
    let status = p1::check_nx1_degeneracy_status(k, b, vertex, eu)?;
    Ok(status.unwrap_or(true))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn face_closing_tangents_propagate_cancellation_only() {
        use crate::topology::edgeuse::p3::NormalizedEval;

        let cancelled = SolidError::Cancelled {
            operation: "test::endpoint_tangent",
        };
        let error = face_closing_tangent(Err(cancelled.clone())).unwrap_err();
        assert_eq!(error, cancelled);
        for error in [
            SolidError::invalid_input(OP_CREATE, "unevaluable endpoint"),
            SolidError::Unsupported {
                operation: OP_CREATE,
                reason: "unsupported endpoint",
            },
        ] {
            assert_eq!(face_closing_tangent(Err(error)).unwrap(), None);
        }
        for (tangent, expected) in [
            (None, None),
            (Some(Vec3::ZERO), None),
            (Some(Vec3::X), Some(Vec3::X)),
        ] {
            let evaluated = NormalizedEval {
                point: Point3::ZERO,
                first_deriv: tangent,
            };
            assert_eq!(face_closing_tangent(Ok(evaluated)).unwrap(), expected);
        }
    }

    #[test]
    fn filleted_edgeuses_other_than_two_are_typed_failures() {
        let corner = |eus: Option<Vec<EdgeuseId>>| {
            FilletCorner::new(FilletCornerKind::NByTwo, None, eus, None, 1e-3, 0.1)
        };
        let e = corner(None).filleted_edgeuses().unwrap_err();
        assert_eq!(
            e.blend_failure(),
            Some(&BlendFailure::CornerInputInvalid {
                input: CornerInput::FilletedEdgeUsesNotGiven {
                    kind: FilletCornerKind::NByTwo
                },
                entity: None,
            }),
            "{e:?}"
        );
        assert_eq!(e.kind(), crate::error::ErrorKind::InvalidInput, "{e:?}");
        assert!(!e.is_defect(), "{e:?}");
        assert_eq!(e.upstream_status(), Some(SM_ERR_NULL_POINTER));
        for given in [0, 1, 3] {
            let at = VertexId::from_index(7);
            let mut c = corner(Some(vec![EdgeuseId::from_index(0); given]));
            c.vertex = Some(at);
            let e = c.filleted_edgeuses().unwrap_err();
            assert_eq!(
                e.blend_failure(),
                Some(&BlendFailure::CornerInputInvalid {
                    input: CornerInput::FilletedEdgeUsesNotTwo {
                        kind: FilletCornerKind::NByTwo,
                        given,
                    },
                    entity: Some(EntityRef::Vertex(at)),
                }),
                "{e:?}"
            );
            assert_eq!(e.entity(), Some(EntityRef::Vertex(at)));
            assert_eq!(e.kind(), crate::error::ErrorKind::InvalidInput, "{e:?}");
            assert!(!e.is_defect(), "{e:?}");
            assert_eq!(e.upstream_status(), Some(SM_ERR));
        }
        let two = [EdgeuseId::from_index(0), EdgeuseId::from_index(1)];
        assert_eq!(
            corner(Some(two.to_vec())).filleted_edgeuses().unwrap(),
            (two[0], two[1])
        );
    }

    /// The curve join is shared with fillet removal, so a curve without a B-spline part
    /// names the join's own cause and the kind, not the corner's patch (`SM_ERR_NULL_POINTER`
    /// as the cast's `NER`).
    #[test]
    fn a_join_of_a_curve_without_b_spline_part_names_the_join_and_the_kind() {
        use crate::curve::composite_curve::CompositeCurve;
        let k = Kernel::default();
        let mut this = Curve::from(CompositeCurve::new(3));
        let mut other = Curve::from(CompositeCurve::new(3));
        let e = join_with(&k, &mut this, true, &mut other, false).unwrap_err();
        assert_eq!(e.operation(), OP_JOIN, "{e:?}");
        assert_eq!(
            e.blend_failure(),
            Some(&BlendFailure::JoinCurveNotBSpline { kind: "composite" }),
            "{e:?}"
        );
        assert_eq!(e.upstream_status(), Some(SM_ERR_NULL_POINTER));
        assert_eq!(e.kind(), crate::error::ErrorKind::Unsupported, "{e:?}");
    }

    #[test]
    fn kinds_map_to_upstream_types_and_names() {
        assert_eq!(
            FilletCornerKind::NByTwo.corner_type(),
            FilletCornerType::NByTwo
        );
        assert_eq!(
            FilletCornerKind::ConcaveNByN.corner_type(),
            FilletCornerType::NByNConcave
        );
        assert_eq!(FilletCornerKind::Open.name(), "SmFilletOpenCorner");
    }

    #[test]
    fn constructor_defaults() {
        let c = FilletCorner::new(FilletCornerKind::Degenerate, None, None, None, 1e-3, 0.1);
        assert!(c.degenerate);
        assert!(c.extended_surface_patch);
        assert!(!c.bevel && !c.blending && !c.chamfer);
        assert_eq!(c.set_back_dist, 0.0);
        let c = FilletCorner::new(FilletCornerKind::NByOne, None, None, None, 1e-3, 0.1);
        assert!(!c.degenerate);
    }

    /// A vertex with a filleted edge use whose side edge uses exist (clockwise
    /// neighbour, radial's counter-clockwise neighbour) but bound no face: the Nx1
    /// degeneracy test's binormal evaluation returns a status (`SmEdgeuse::EvaluateBinormal`
    /// on a non-loop edge use), which `Create`'s `if (CheckNx1Degeneracy(...))` reads as
    /// true. The standalone helper keeps the status.
    #[test]
    fn nx1_degeneracy_status_selects_the_degenerate_corner() {
        use crate::geom::extent1d::Extent1d;
        use crate::topology::{Edgeuse, EdgeuseOwner, Vertexuse, VertexuseOwner};

        let k = Kernel::default();
        let mut b = Brep::new();
        let v = b.add_vertex(Point3::new(0.0, 0.0, 0.0)).unwrap();
        let w = b.add_vertex(Point3::new(1.0, 0.0, 0.0)).unwrap();
        let e_fil = b.add_edge(v, w).unwrap();
        let e_side = b.add_edge(v, w).unwrap();
        for e in [e_fil, e_side] {
            b.edge_mut(e).unwrap().interval = Extent1d::from_min_max(0.0, 1.0);
        }
        let add_eu = |b: &mut Brep, e: EdgeId, orientation: OrientType, at: VertexId| {
            let eu = b
                .add_edgeuse_record(Edgeuse {
                    edge: Some(e),
                    owner: EdgeuseOwner::Unknown,
                    orientation,
                    ..Edgeuse::default()
                })
                .unwrap();
            let vu = b
                .add_vertexuse_record(Vertexuse {
                    vertex: Some(at),
                    owner: VertexuseOwner::Edgeuse(Some(eu)),
                    ..Vertexuse::default()
                })
                .unwrap();
            b.edgeuse_mut(eu).unwrap().vertexuse = Some(vu);
            b.edge_mut(e).unwrap().edgeuses.push(eu);
            b.vertex_mut(at).unwrap().vertexuses.push(vu);
            eu
        };
        let fil = add_eu(&mut b, e_fil, OrientType::Same, v);
        let fil_radial = add_eu(&mut b, e_fil, OrientType::Opposite, w);
        let side1 = add_eu(&mut b, e_side, OrientType::Same, v);
        let side1_mate = add_eu(&mut b, e_side, OrientType::Opposite, w);
        // the clockwise neighbour of the filleted edge use and the counter-clockwise
        // neighbour of its radial coincide: the 2x1 case, the second side is its mate
        b.edgeuse_mut(fil).unwrap().cw = Some(side1);
        b.edgeuse_mut(fil_radial).unwrap().ccw = Some(side1);
        // Create's walk closes through the mate's clockwise neighbour
        b.edgeuse_mut(side1_mate).unwrap().cw = Some(fil_radial);

        let raw = p1::check_nx1_degeneracy(&k, &mut b, v, fil);
        assert!(
            raw.as_ref().is_err_and(|e| e.upstream_status().is_some()),
            "{raw:?}"
        );
        assert!(check_nx1_degeneracy(&k, &mut b, v, fil).unwrap());

        // through Create: the status selects the degenerate corner ...
        let (exec, solvers) = one_solver(fil);
        let c = FilletCorner::create(&k, &mut b, v, &[fil], &exec, &solvers).unwrap();
        assert_eq!(c.map(|c| c.kind), Some(FilletCornerKind::Degenerate));

        // ... while a null dereference inside the test (the side edge use without
        // vertex use) is a guard, not a status, and fails the construction
        b.edgeuse_mut(side1).unwrap().vertexuse = None;
        let raw = p1::check_nx1_degeneracy(&k, &mut b, v, fil);
        assert!(
            matches!(raw, Err(SolidError::InvalidInput { .. })),
            "{raw:?}"
        );
        let r = FilletCorner::create(&k, &mut b, v, &[fil], &exec, &solvers);
        assert!(matches!(r, Err(SolidError::InvalidInput { .. })), "{r:?}");
    }

    /// An executive with one base linear solver for `eu` (the tolerances `Create` reads).
    fn one_solver(eu: EdgeuseId) -> (FilletExecutiveData, Vec<FilletSolver>) {
        let mut exec = FilletExecutiveData::default();
        exec.edgeuse_solver_map.insert(eu, FilletSolverId(0));
        let mut fs = FilletSolver::new(1e-3, 1e-3, 0.01);
        fs.fsg = Some(crate::blend::fillet_solver::p1::FilletSurfaceGenerator::Linear);
        (exec, vec![fs])
    }

    /// The same vertex with side loop edge uses whose edge carries an `SmOffsetCurve`
    /// with a zero binormal (base line along `z`, offset-plane normal `z`): upstream's
    /// `SmOffsetCurve::Evaluate` returns `SM_ERR_INVALID_INPUT` from `SER(sUBin.Unitize())`
    /// before the binormal evaluation reads the face, `CheckNx1Degeneracy` forwards it and
    /// `Create` reads the nonzero value as true. The Rust evaluator reports the same
    /// failure as `InvalidInput`, which the wrapper must read as true too.
    #[test]
    fn nx1_degeneracy_evaluator_status_selects_the_degenerate_corner() {
        use crate::curve::line::Line;
        use crate::curve::offset_curve::OffsetCurve;
        use crate::geom::extent1d::Extent1d;
        use crate::topology::{Edgeuse, EdgeuseOwner, Vertexuse, VertexuseOwner};

        let k = Kernel::default();
        let mut b = Brep::new();
        let v = b.add_vertex(Point3::new(0.0, 0.0, 0.0)).unwrap();
        let w = b.add_vertex(Point3::new(0.0, 0.0, 1.0)).unwrap();
        let e_fil = b.add_edge(v, w).unwrap();
        let e_side = b.add_edge(v, w).unwrap();
        let ivl = Extent1d::from_min_max(0.0, 1.0);
        for e in [e_fil, e_side] {
            b.edge_mut(e).unwrap().interval = ivl;
        }
        let line = Line::from_points(Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 0.0, 1.0), 3);
        let offset = OffsetCurve::new(
            3,
            Curve::from(line),
            ivl,
            Vec3::new(0.0, 0.0, 1.0),
            1.0,
            false,
        )
        .unwrap();
        b.edge_mut(e_side).unwrap().curve = Some(Curve::from(offset));
        let add_eu = |b: &mut Brep,
                      e: EdgeId,
                      orientation: OrientType,
                      at: VertexId,
                      owner: EdgeuseOwner| {
            let eu = b
                .add_edgeuse_record(Edgeuse {
                    edge: Some(e),
                    owner,
                    orientation,
                    ..Edgeuse::default()
                })
                .unwrap();
            let vu = b
                .add_vertexuse_record(Vertexuse {
                    vertex: Some(at),
                    owner: VertexuseOwner::Edgeuse(Some(eu)),
                    ..Vertexuse::default()
                })
                .unwrap();
            b.edgeuse_mut(eu).unwrap().vertexuse = Some(vu);
            b.edge_mut(e).unwrap().edgeuses.push(eu);
            b.vertex_mut(at).unwrap().vertexuses.push(vu);
            eu
        };
        let fil = add_eu(&mut b, e_fil, OrientType::Same, v, EdgeuseOwner::Unknown);
        let fil_radial = add_eu(
            &mut b,
            e_fil,
            OrientType::Opposite,
            w,
            EdgeuseOwner::Unknown,
        );
        // the side edge uses bound a loop: the evaluation reaches the curve
        let side1 = add_eu(
            &mut b,
            e_side,
            OrientType::Same,
            v,
            EdgeuseOwner::Loopuse(None),
        );
        let side1_mate = add_eu(
            &mut b,
            e_side,
            OrientType::Opposite,
            w,
            EdgeuseOwner::Loopuse(None),
        );
        b.edgeuse_mut(fil).unwrap().cw = Some(side1);
        b.edgeuse_mut(fil_radial).unwrap().ccw = Some(side1);
        b.edgeuse_mut(side1_mate).unwrap().cw = Some(fil_radial);

        let raw = p1::check_nx1_degeneracy(&k, &mut b, v, fil);
        assert!(
            matches!(raw, Err(SolidError::InvalidInput { .. })),
            "{raw:?}"
        );
        assert!(check_nx1_degeneracy(&k, &mut b, v, fil).unwrap());

        // through Create: the evaluator's status selects the degenerate corner
        let (exec, solvers) = one_solver(fil);
        let c = FilletCorner::create(&k, &mut b, v, &[fil], &exec, &solvers).unwrap();
        assert_eq!(c.map(|c| c.kind), Some(FilletCornerKind::Degenerate));
    }

    fn box_corner() -> Result<(Kernel, Brep, VertexId, Vec<EdgeuseId>)> {
        let mut k = Kernel::default();
        let b = crate::primitive::api_primitives::create_box(&mut k, Point3::ZERO, 2.0, 3.0, 4.0)?;
        let vertex = b
            .vertices()
            .ids()
            .next()
            .ok_or_else(|| invalid(OP_CREATE, "box vertex"))?;
        let mut edges = std::collections::BTreeSet::new();
        let mut outgoing = Vec::new();
        for &vu in &b.vertex(vertex)?.vertexuses {
            if let Some(eu) = crate::topology::vertexuse::edgeuse(&b, vu)? {
                if let Some(edge) = eu1::edge(&b, eu)? {
                    if edges.insert(edge) {
                        outgoing.push(eu);
                    }
                }
            }
        }
        Ok((k, b, vertex, outgoing))
    }

    #[test]
    fn factory_borrows_live_solver_state_in_edgeuse_order() {
        use std::cell::RefCell;

        let (k, mut b, vertex, outgoing) = box_corner().unwrap();
        assert_eq!(outgoing.len(), 3);
        let mut solvers = [
            FilletSolver::new(0.03, 0.1, 0.3),
            FilletSolver::new(0.02, 0.1, 0.2),
            FilletSolver::new(0.01, 0.1, 0.1),
        ];
        for solver in &mut solvers {
            solver.fsg = Some(crate::blend::fillet_solver::p1::FilletSurfaceGenerator::Linear);
        }
        let seen = RefCell::new(Vec::new());
        let corner = FilletCorner::create_with_solver_lookup(
            &k,
            &mut b,
            vertex,
            &outgoing,
            &[],
            |_| true,
            |eu| {
                seen.borrow_mut().push(eu);
                let index = outgoing
                    .iter()
                    .position(|&candidate| candidate == eu)
                    .unwrap();
                Ok(solvers.get(index).unwrap())
            },
        )
        .unwrap()
        .unwrap();
        assert_eq!(*seen.borrow(), outgoing);
        assert_eq!(corner.kind, FilletCornerKind::ConvexNByN);
        assert_eq!(corner.approx_tol_3d, 0.01);
        assert_eq!(corner.tangency_tol_radians, 0.1);

        // The next factory call sees the same owned solver's updated state.
        solvers.get_mut(1).unwrap().approx_tol_3d = 0.001;
        let corner = FilletCorner::create_with_solver_lookup(
            &k,
            &mut b,
            vertex,
            &outgoing,
            &[],
            |_| true,
            |eu| {
                let index = outgoing
                    .iter()
                    .position(|&candidate| candidate == eu)
                    .unwrap();
                Ok(solvers.get(index).unwrap())
            },
        )
        .unwrap()
        .unwrap();
        assert_eq!(corner.approx_tol_3d, 0.001);
    }

    #[test]
    fn factory_lookup_failure_preserves_native_lazy_prefix() {
        use std::cell::RefCell;

        let (k, mut b, vertex, outgoing) = box_corner().unwrap();
        assert_eq!(outgoing.len(), 3);
        let mut solver = FilletSolver::new(0.01, 0.1, 0.1);
        solver.fsg = Some(crate::blend::fillet_solver::p1::FilletSurfaceGenerator::Linear);
        let seen = RefCell::new(Vec::new());
        let failure = invalid("factory_lookup_test", "second solver unavailable");
        let result = FilletCorner::create_with_solver_lookup(
            &k,
            &mut b,
            vertex,
            &outgoing,
            &[],
            |_| true,
            |eu| {
                seen.borrow_mut().push(eu);
                if seen.borrow().len() == 2 {
                    Err(failure.clone())
                } else {
                    Ok(&solver)
                }
            },
        );
        assert_eq!(result.unwrap_err(), failure);
        assert_eq!(*seen.borrow(), outgoing.get(..2).unwrap());

        // Invalid topology fails before the first native solver read.
        seen.borrow_mut().clear();
        b.edgeuse_mut(*outgoing.first().unwrap()).unwrap().cw = None;
        let result = FilletCorner::create_with_solver_lookup(
            &k,
            &mut b,
            vertex,
            &outgoing,
            &[],
            |_| true,
            |eu| {
                seen.borrow_mut().push(eu);
                Ok(&solver)
            },
        );
        assert!(result.is_err());
        assert!(seen.borrow().is_empty());
    }

    /// A split cap has four boundary pieces. Without a usable end patch, neither
    /// entrypoint may silently skip the face and report success (#25320 review).
    #[test]
    fn split_wide_cap_without_end_patch_is_refused_by_both_entrypoints() {
        let mut k = Kernel::default();
        let mut target = Brep::new();
        let mut pseudo = FilletBrep::new();
        let mut exec = FilletExecutiveData::default();
        let mut corner = FilletCorner::new(FilletCornerKind::NByOne, None, None, None, 1e-3, 0.1);
        // Only the boundary count is inspected: a rejected end surface must fail
        // before either entrypoint tries to build or look up any geometry.
        corner.edges = (0..4).map(EdgeId::from_index).collect();
        corner.extended_surface_patch = false;
        assert!(corner.wide_cap());
        let mut env = CornerEnv {
            k: &mut k,
            target: &mut target,
            pseudo: &mut pseudo,
            exec: &mut exec,
            corner: None,
            solvers: &mut [],
            fillet: None,
        };
        let direct = corner.create_corner_patch_nx1(&mut env).unwrap_err();
        let mut no_note = |_: &FilletCorner| {};
        let through_patch = env
            .with_patch_env(|patch| {
                corner.create_corner_patch_nx1_with(patch, |_| None, &mut no_note)
            })
            .unwrap_err();
        for error in [direct, through_patch] {
            assert_eq!(
                error.blend_failure(),
                Some(&BlendFailure::CornerShapeNotBuilt(
                    CornerShape::WideCapEndFaceNotExtended,
                ))
            );
            assert_eq!(error.upstream_status(), Some(SM_ERR));
            assert_eq!(error.kind(), crate::error::ErrorKind::Unsupported);
            assert!(!error.is_defect());
        }
        assert!(corner.surfaces.is_empty());
        assert!(corner.surface_faces.is_empty());
    }

    /// A cap that stops at the end face's corner has three edges, as a plain cap has, and
    /// the rib's piece past the corner beside them. It needs its end patch all the same;
    /// a plain cap of three edges does not.
    #[test]
    fn a_cap_that_stops_at_the_corner_needs_its_end_patch() {
        let mut corner = FilletCorner::new(FilletCornerKind::NByOne, None, None, None, 1e-3, 0.1);
        corner.edges = (0..3).map(EdgeId::from_index).collect();
        corner.extended_surface_patch = false;
        assert!(corner.cap_needs_its_end_patch().is_ok());
        corner.foot_ribs = vec![EdgeId::from_index(3)];
        assert!(!corner.wide_cap());
        let e = corner.cap_needs_its_end_patch().unwrap_err();
        assert_eq!(
            e.blend_failure(),
            Some(&BlendFailure::CornerShapeNotBuilt(
                CornerShape::WideCapEndFaceNotExtended,
            ))
        );
        corner.extended_surface_patch = true;
        assert!(corner.cap_needs_its_end_patch().is_ok());
    }

    #[test]
    fn calc_corner_geom_early_outs() {
        let mut k = Kernel::default();
        let mut target = Brep::new();
        let mut pseudo = FilletBrep::new();
        let mut exec = FilletExecutiveData::default();
        let mut env = CornerEnv {
            k: &mut k,
            target: &mut target,
            pseudo: &mut pseudo,
            exec: &mut exec,
            corner: None,
            solvers: &mut [],
            fillet: None,
        };
        let mut c = FilletCorner::new(FilletCornerKind::FourByThree, None, None, None, 1e-3, 0.1);
        assert!(c.calc_corner_geom(&mut env).is_ok());
    }

    #[test]
    fn create_rejects_empty() {
        let k = Kernel::default();
        let mut b = Brep::new();
        let v = b.add_vertex(Point3::new(0.0, 0.0, 0.0)).unwrap();
        let r = FilletCorner::create(&k, &mut b, v, &[], &FilletExecutiveData::default(), &[]);
        assert!(r.is_err());
    }
}
