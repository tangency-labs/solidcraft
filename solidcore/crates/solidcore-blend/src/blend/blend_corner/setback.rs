//! The blend corner's Setback: where every edge at a vertex is blended, three or more, each
//! blend stops at its setback from the vertex and the hole they leave is filled by the
//! setback split ([`crate::blend::blend_setback`]), to G1, or to G2 for curvature-continuous
//! sections (or rounds eased into them).
//!
//! Upstream: none (pinned SMLib builds such a vertex as an `NxN` corner). The fork's
//! `source/SMLib/src/SmBlendCornerSetback.cpp`, `source/SMLib/inc/SmBlendCorner.h`
//! (tangency-labs/smlib 61547af, 1506e2f, ac8b4f8, f1d81f4; smlib#104; open corners
//! ef57570, smlib#125).
//!
//! The corner's topology in the executive's pseudo B-rep, for faces `F_i` at the vertex
//! (`F_i` between blended edges `i - 1` and `i`, `m_pAllEUs`'s order): on each face the rail
//! end of the blend before it (`M_i`, `SM_FV_MATE` of `S_(i-1)`), the fill's base point there
//! (`B_i`, `SM_FV_PRECOMPUTED`) and the rail end of the blend after it (`S_i`,
//! `SM_FV_SETBACK`: its section square to its edge at the setback); edges `M_i-B_i` and
//! `B_i-S_i`, the two halves of the face's spring curve (`SM_FE_PRECOMPUTED`, on `F_i`), and
//! `S_i-M_(i+1)`, blend i's end section (`SM_FE_CROSS_SECTION`). The rails and sections are
//! the executive's; the fill, its base points and its spring curves are built once the
//! blends' surfaces exist (and are eased, for an eased setback): the spring curves are the
//! setback patches' sides on the faces, the base points their inner corners. The fill's 2n
//! patches become faces of their own, bounded by their iso-curves, and are stitched to the
//! blends' faces and to each other with the rest.
//!
//! | Rust                         | Fork                                                  |
//! |------------------------------|-------------------------------------------------------|
//! | [`SetbackCorner`]            | `SmBlendCorner`'s `m_vSetBacks`, `m_lFillOrder`, `m_bConvexSetBack`, `m_bSetBackOverflows`, `m_pFill` |
//! | [`SetBackFill`], [`set_back_fill_of`] | `SmFilletExecutive::SetBackFill`, `GetSetBackFill` |
//! | [`SetbackRefusal`]           | `SetBackNotBuilt`, the corner's `NoteError` and `NoteFitSetBack` (its `refusal` as data: solidcore's) |
//! | [`classify_setback`]         | `SmBlendCorner::ClassifySetBack`                      |
//! | [`make_setback_topology`]    | `SmBlendCorner::MakeSetBackTopology`                  |
//! | [`build_setback_fill`]       | `SmBlendCorner::BuildSetBackFill`                     |
//! | [`create_setback_patches`]   | `SmBlendCorner::CreateSetBackPatches`                 |
//! | `open_setback_springs` (private) | `SmBlendCorner::OpenSetBackSprings` (ef57570)     |
//! | `one_weight_polynomial` (private) | `sm_SbOneWeightPolynomial` (ef57570)             |
//! | [`FilletCorner::is_setback_open`] | `SmBlendCorner::IsSetBackOpen` (ef57570)         |
//! | `away_from` (private)        | `sm_SbAwayFrom`                                       |
//! | `corner_planes` (private)    | `sm_SbCornerPlanes`                                   |
//! | `edge_blended` (private)     | `sm_SbEdgeBlended`                                    |
//! | `set_backs` (private)        | `sm_SbSetBacks`                                       |
//! | [`SetbackSolvers`]           | the corner's `SmFilletVertex::CalcSetBackVert` calls (37c9e1d) |
//! | `quadric_face` (private)     | `sm_SbQuadricFace` (37c9e1d)                          |
//! | `corner_quadrics` (private)  | `sm_SbCornerPlanes`'s `pbCurved` (37c9e1d)            |
//! | `along_edge` (private)       | `sm_SbAlongEdge` (37c9e1d)                            |
//! | `curved_least` (private)     | `sm_SbCurvedLeast` (37c9e1d)                          |
//! | `gather_ends` (private)      | `BuildSetBackFill`'s `gather`                         |
//! | `grow_curved` (private)      | `BuildSetBackFill`'s growth beside curved faces (37c9e1d) |
//! | `springs_on_faces`, `springs_refusal`, `largest_clear_scale`, `pieces_hold`, `edge_to_setback` (private) | none (solidcore#2343 (d)) |
//!
//! Deviations: the Setback's own members are kept in [`SetbackCorner`] on the corner
//! ([`FilletCorner::setback`]) from its creation (`SetFillOrder`) until its patches are
//! faces. The fork's corner notes its refusal on the executive itself; here it is returned
//! ([`SetbackRefusal`]) and the session notes it. The executive's set-back fills
//! (`m_vSetBackFills`) are the session's, passed in (WR-697). No recursion. Beside curved faces
//! (solidcore#2343, built in solidcore from the fork's work in progress at 37c9e1d, no fork
//! commit): the curved faces
//! are found apart from `corner_planes` (`corner_quadrics`); the
//! fork's `SBSCALE` environment override of the rule is not taken; the executive's
//! `CalcSetBackVert` is reached through [`SetbackSolvers`]; a failing call within a growth
//! trial is that call's error, where the fork's trial counts it as not certified. The
//! corner's side of each blend's end section (`gather_ends`) is the side its edge runs on to
//! the vertex there, from the edge's direction at the setback, not the end of its rails
//! nearer the vertex as the fork's `gather` takes it: a round on an arc, extended past a far
//! corner that does not blend, comes back round nearer the vertex than a long setback's end
//! section (solidcore#2835). Beside a curved face each spring curve is checked to stay inside
//! its trimmed face before the fill is made, and again at setbacks the growth finds; a
//! setback that takes one off its face is refused, naming the largest that keeps every one
//! on its face, or none where none down to the rails' crossing does or the growth's
//! setbacks take one off (solidcore#2343 (d); the fork's ruling checked the curve's parameter-plane
//! control triangle instead, and built no check). Likewise the piece the corner takes out of
//! each face, between its spring curve and the vertex, is checked to hold no other edge or
//! loop of the face ([`crate::blend::blend_corner::piece`], #2343 (d) condition 2); a setback
//! whose piece holds one, or is not shown not to, is refused, naming the largest at which
//! neither condition fails.
//!
//! [`FilletCorner::setback`]: crate::blend::fillet_corner::p3::FilletCorner::setback

use crate::math::det;
use std::sync::Arc;

use crate::blend::blend_corner::ball::{
    bad_input, bad_setup, corner_input, defect, edge_use_without_edge, face_without_surface,
    missing_defect, solver_input, solver_of_edgeuse_or_mate, unbuildable, unbuildable_missing,
    BallSolvers,
};
use crate::blend::blend_corner::on_face::{self, Clearance};
use crate::blend::blend_corner::piece::{
    restrict, section_trace, CornerPiece, Decision, OtherEdge,
};
use crate::blend::blend_corner::swept::fmt_g;
use crate::blend::blend_corner::{BlendCorner, BlendCornerEvent};
use crate::blend::blend_refusal::{
    BlendRefusal, SetbackTooLongWhy, SetbackTooShortWhy, SetbackUncertifiedWhy,
};
use crate::blend::blend_setback::{
    bisect_thousandths, certified_scale, containment_kept, distances, fill_hole_counted,
    fill_hole_probe, fill_hole_probe_with_spring_lifts, fill_hole_with_spring_lifts,
    model_end_reversal, model_rounds, past_crossing, same_nurb_form, spring_curve, unequal_radii,
    Edge, Face, FaceKind, FacePlane, Fill, FillStats, Probe, Round, SpringCurve,
};
use crate::blend::fillet_corner::p1::{face_by_two_edgeuses, test_g1_continuity};
use crate::blend::fillet_corner::p3::{CornerPatchEnv, FilletCorner, FilletCornerKind};
use crate::blend::fillet_corner::topology::new_corner_vertex;
use crate::blend::fillet_exact::{BlendQuadric, QuadricKind};
use crate::blend::fillet_geom::p1::{
    CornerLookup, FilStatus, FilletBrep, FilletCornerId, FilletEdgeType, FilletErrorType,
    FilletGeomId, FilletVertexType,
};
use crate::blend::fillet_geom::p2::{set_back_frame, set_back_params};
use crate::blend::fillet_geom::p4::set_edge_curve;
use crate::blend::fillet_section::tay::WedgeRule;
use crate::blend::fillet_solver::p1::{
    FilletSolverType, FilletSurfaceGenerator, FilletSurfaceGeneratorType,
};
use crate::blend::fillet_solver::p5::is_concave_edge;
use crate::curve::curve::Curve;
use crate::curve::line::Line;
use crate::error::blend::{
    BlendFailure, CornerInput, CornerStep, EaseStop, FilletSetUp, SolverFailure,
};
use crate::error::{EntityRef, Failure, Result, SolidError, SM_ERR};

use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::global_solver::SolverOperation;
use crate::geom::vector3d::sqrt;
use crate::intersect::point_class::PointClassType;
use crate::kernel::Kernel;
use crate::math::{Point2, Point3, Vec3, BIG_DOUBLE, EFF_ZERO, EFF_ZERO_SQRT};
use crate::nurbs::b_spline_curve::p1::{BSplineCurveForm, CanonicalData, KnotType};
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::nurbs::b_spline_surface::p2::IsoCurveOptions;
use crate::nurbs::b_spline_surface::SurfParamType;
use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
use crate::nurbs::knots::Side;
use crate::surface::procedural_blend::corner::{CornerDefinition, SetbackFill};
use crate::surface::side::Bracket;
use crate::surface::surface::Surface;
use crate::topology::brep::p7::{make_face_with_curves, FaceCurvesInput};
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::face::p2 as face2;
use crate::topology::face::p4 as face4;
use crate::topology::{edge, vertex, Brep, EdgeId, EdgeuseId, FaceId, VertexId};

const OP_CLASSIFY: &str = "blend::blend_corner::setback::classify_setback";
const OP_TOPOLOGY: &str = "blend::blend_corner::setback::make_setback_topology";
const OP_FILL: &str = "blend::blend_corner::setback::build_setback_fill";
const OP_PATCHES: &str = "blend::blend_corner::setback::create_setback_patches";

/// A curve evaluated with its first (or second) derivative returns them.
const WHY_DERIVATIVES: &str = "a curve evaluated to an order returns its derivatives to it";
/// The corner's per-edge lists (its faces, radii, planes, setbacks and room) are built one
/// per ring edge use, and its ring is the one they were built from.
const WHY_PER_EDGE: &str = "the setback corner's per-edge lists hold one entry per ring edge use";
/// The setback fill checked the corner's vertex, setback and ring before reading them.
const WHY_CHECKED: &str = "the setback fill checked the corner's vertex, setback and ring first";
/// The setback topology pushed three vertices per edge onto the corner before reading them.
const WHY_MADE_VERTICES: &str = "the setback topology made three corner vertices per edge";
/// A fillet edge the setback topology just made has its primary edge use.
const WHY_PRIMARY: &str = "a fillet edge the setback topology made has a primary edge use";
/// The setback fill checked that the corner holds three vertices and three edges per edge.
const WHY_VERTICES_CHECKED: &str =
    "the setback fill checked three corner vertices and edges per edge";
/// The hole fill makes two patches per edge and names, for each interior patch, one of the
/// corner's faces.
const WHY_FILL_SHAPE: &str =
    "the setback fill holds two patches per edge, each interior one on a corner face";

/// The target body's edge `e`, which the corner reads, has no curve: the caller's input
/// ([`BlendFailure::EdgeWithoutCurve`], status `SM_ERR_NULL_POINTER`, the site's).
#[track_caller]
fn edge_without_curve(op: &'static str, e: EdgeId) -> SolidError {
    SolidError::blend_at(op, BlendFailure::EdgeWithoutCurve, EntityRef::Edge(e))
}

/// The ring edge use `eu` of the caller's corner whose edge (or its mate's) has no fillet
/// solver ([`CornerInput::RingEdgeUseWithoutSolver`]).
#[track_caller]
fn ring_without_solver(op: &'static str, eu: EdgeuseId) -> SolidError {
    bad_input(
        op,
        CornerInput::RingEdgeUseWithoutSolver,
        Some(EntityRef::Edgeuse(eu)),
    )
}

/// The Setback's own members on a blend corner that is one.
#[derive(Debug, Clone)]
pub struct SetbackCorner {
    /// `m_vSetBacks`: each blended edge's setback, in the corner's `m_pAllEUs` order.
    pub setbacks: Vec<f64>,
    /// `m_lFillOrder`: the fill's order (1: G1, 2: G2).
    pub fill_order: usize,
    /// `m_bConvexSetBack`: whether the corner's edges are convex.
    pub convex: bool,
    /// `m_bSetBackOverflows`: the rule's setbacks do not fit, the blends overflow (refused
    /// if the corner is built). Not set where an asked setback overlaps
    /// ([`Self::asked_overlap`]), which is refused instead.
    pub overflows: bool,
    /// `m_vSetBackRoom` (the fork's 37c9e1d): each blended edge's room, its length less the
    /// far end's claim (what a setback grown beside a curved face is held within). Beside a
    /// curved face the length is the edge's arc length, as the setbacks are measured along
    /// it; between planes (straight edges) the distance between its ends.
    pub room: Vec<f64>,
    /// Not the fork (solidcore#2343 (d)): each blended edge's least setback, where the
    /// rails of the rounds beside it cross (`sm_SbSetBacks`'s `rvLeast`); a setback below it
    /// is too short.
    pub least: Vec<f64>,
    /// Not the fork (#13649): a setback asked at the corner that overlaps on an edge whose far
    /// end makes no claim ([`SetbackTooLongWhy::Overlap`]; [`overlapping_setbacks`] refuses
    /// the others before the trace): the largest that does not ([`overlap_largest`]).
    /// The corner is made meanwhile at the rule's setbacks, each held to half its room (only
    /// so that its vertices can be placed), and [`build_setback_fill`] refuses it once the far
    /// corners' cuts on the rounds' rails are seen, naming the lesser bound.
    pub asked_overlap: Option<f64>,
    /// Not the fork: a setback asked at a planar G1 corner that its model's rounds
    /// (`certified_scale`) certify only grown. The corner is made at the grown setbacks, and
    /// [`build_setback_fill`] refuses the one asked, naming the setback its real rounds' fill
    /// certifies (the model's, or its next thousandth, or the growth's), so that the setback
    /// named builds when asked for.
    pub model_named: Option<f64>,
    /// Not the fork (solidcore#2343 (d)): beside a curved face, the spring curves the corner
    /// checked against its faces' other edges, one per face, at the setbacks it is built
    /// with (`springs_on_faces`, from the same vertices as the fill);
    /// empty elsewhere, and where they are not made. The fill's spring edges are these
    /// curves; only tests read them.
    pub springs: Vec<SpringCurve>,
    /// `m_pFill`: the fill, from the edge geometry until the patches take it.
    pub fill: Option<Fill>,
    /// `m_bSetBackOpen` (the fork's ef57570, smlib#125): an open G1 corner, its spring
    /// curves made in closed form ([`build_setback_fill`]), no fill and no patches.
    pub open: bool,
    /// Not the fork (#2488): the fill's definition, which
    /// its patches keep.
    pub definition: Option<Arc<SetbackFill>>,
}

impl Default for SetbackCorner {
    /// The constructor's: `m_lFillOrder(1)`, `m_bConvexSetBack(TRUE)`,
    /// `m_bSetBackOverflows(FALSE)`, `m_bSetBackOpen(FALSE)`, no setbacks and no fill.
    fn default() -> Self {
        Self {
            setbacks: Vec::new(),
            fill_order: 1,
            convex: true,
            overflows: false,
            room: Vec::new(),
            least: Vec::new(),
            asked_overlap: None,
            model_named: None,
            springs: Vec::new(),
            fill: None,
            open: false,
            definition: None,
        }
    }
}

/// [`classify_setback`]'s answer: the corner's event and, for the Setback, its fill's order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SetbackClass {
    /// [`BlendCornerEvent::Setback`], or [`BlendCornerEvent::None`] where the corner is not one.
    pub event: BlendCornerEvent,
    /// The fill's order (1: G1, 2: G2).
    pub order: usize,
}

/// The blend corner's Setback of fill order `order` at `corner`'s vertex, on its edge uses
/// (`SmFilletCorner::Create`'s N x N case taking the Setback, smlib#104 61547af), its setback
/// and ease the ones set on `corner`.
#[must_use]
pub fn setback_corner_of(corner: &FilletCorner, order: usize) -> FilletCorner {
    let mut setback = FilletCorner::new(
        FilletCornerKind::NByTwo,
        corner.vertex,
        corner.solver_eus.clone(),
        corner.all_eus.clone(),
        corner.approx_tol_3d,
        corner.tangency_tol_radians,
    );
    setback.blend = Some(BlendCorner {
        event: BlendCornerEvent::Setback,
        turn: crate::blend::blend_corner::BlendTurn::Mitre,
        end: crate::blend::blend_corner::BlendEnd::OnEndFace,
    });
    setback.setback = Some(SetbackCorner::with_order(order));
    setback.set_back_dist = corner.set_back_dist;
    setback.ease_dist = corner.ease_dist;
    setback
}

impl FilletCorner {
    /// `SmBlendCorner::IsSetBackOpen` (the fork's ef57570): an open G1 setback corner, its
    /// hole bounded by its sections and spring curves, no patches.
    #[must_use]
    pub fn is_setback_open(&self) -> bool {
        self.blend.is_some_and(BlendCorner::is_setback)
            && self.setback.as_ref().is_some_and(|sb| sb.open)
    }
}

impl SetbackCorner {
    /// The Setback of fill order `order` (`SetFillOrder`).
    #[must_use]
    pub fn with_order(order: usize) -> Self {
        Self {
            fill_order: order,
            ..Self::default()
        }
    }
}

/// `SmFilletExecutive::SetBackFill`: a corner asked to be set back, before the corners are
/// made (`SetSetBackFill`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SetBackFill {
    /// `m_cpVertex`.
    pub vertex: VertexId,
    /// `m_dSetBack`: its setback along every edge there.
    pub setback: f64,
    /// `m_dEase`: the ease before it (0: none).
    pub ease: f64,
    /// `m_bOpen`: left open, for the caller to fill.
    pub open: bool,
}

/// Whether `corner` builds a setback it is given with `SetSetBackDist`: the blend corner's
/// Setback (its setbacks, [`SetbackCorner::setbacks`]), or an N x N corner of one convexity
/// that no blend corner took (`SmFilletConvexNxNCorner`'s setback corner, to which
/// `SmFilletConcaveNxNCorner` hands its own). The fork's dc757a6 deletes the N x N setback
/// paths; solidcore keeps them (WR-697 addendum `setback-asked-not-built-refused`), as the
/// Setback does not build every corner they do: one [`classify_setback`] does not take
/// (variable rounds, mixed convexity, edges tangent at the vertex, an ease or an open hole
/// beside a curved face). Three equal rounds of one convexity, convex or concave, which a
/// set-back vertex keeps from the Ball, are the Setback once a setback is set on their corner
/// (solidcore#2933, classified when the corners are filleted), beside a curved face as
/// between planes.
#[must_use]
pub fn builds_setback(corner: &FilletCorner) -> bool {
    match corner.blend {
        Some(blend) => blend.is_setback(),
        None => matches!(
            corner.kind,
            FilletCornerKind::ConvexNByN | FilletCornerKind::ConcaveNByN
        ),
    }
}

/// Not the fork's (solidcore-native, WR-697 addendum `setback-asked-not-built-refused`; the
/// fork refuses this only in its capi): whether a setback set on the made `corner`
/// (`SetSetBackDist`, its [`FilletCorner::set_back_dist`]) would be dropped, the corner
/// building none ([`builds_setback`]). The session refuses it ([`SETBACK_NOT_BUILT`], `CornerUnsupported`) instead of building the corner
/// without it, and refuses a `SetSetBackFill` request at such a corner when the corners are
/// made. An N x N corner is never refused, as before the port: it builds the setback set on
/// it, and ignores a `SetSetBackFill` request (which only the Setback reads).
#[must_use]
pub fn asked_setback_not_built(corner: &FilletCorner) -> bool {
    corner.set_back_dist > 0.0 && !builds_setback(corner)
}

/// The refusal's comment for [`asked_setback_not_built`].
pub const SETBACK_NOT_BUILT: &str =
    "Fillet Error: a setback is asked for at a corner that builds none (neither the blend corner's Setback nor an N x N corner), so it would not be built";

/// The refusal's comment for a setback with an ease set on a made corner that is the Setback
/// beside a curved face, whose fill is G1 only ([`classify_setback`]): built without the ease
/// it would not be the setback asked.
pub const SETBACK_EASE_NOT_BUILT: &str =
    "Fillet Error: a setback with an ease is asked for at a setback corner beside a curved face, whose fill is G1 only, so it would not be built as asked";

/// The setback asked at `vertex`: its fill's ([`set_back_fill_of`]), else the setback set on
/// its corner ([`FilletCorner::set_back_dist`]); `0` for none.
fn asked_at(corners: &[FilletCorner], fills: &[SetBackFill], vertex: VertexId) -> f64 {
    if let Some(f) = set_back_fill_of(fills, vertex) {
        return f.setback;
    }
    corners
        .iter()
        .find(|c| c.filleted_vertex() == Some(vertex))
        .map_or(0.0, |c| c.set_back_dist.max(0.0))
}

/// The ease asked at `vertex` with its fill ([`set_back_fill_of`]); `0` for none (a corner's
/// set setback has none).
fn ease_at(fills: &[SetBackFill], vertex: VertexId) -> f64 {
    set_back_fill_of(fills, vertex).map_or(0.0, |f| f.ease.max(0.0))
}

/// Not the fork's (#3145): the setbacks asked at the made `corners` (their fills or their
/// set setbacks, [`asked_at`]) that overlap on an edge, refused
/// ([`SetbackTooLongWhy::Overlap`]) before the blends are traced, at every set-back corner
/// but the Setback (below). On each edge at the corner the setback, its ease
/// and the far end's claim (its fill's setback and ease, or the setback set on its corner; 0
/// where it has none) must leave the edge some length: a setback at `length - ease - far`
/// would leave the edge's round none, so that bound is open, and the refusal names the least
/// of it over the corner's edges less the fit margin, a thousand of the edge's tolerances
/// (docs/generic-blend.md section 3.5). The length is certified, a bracket
/// ([`Curve::length_bound`], #3184): the named `largest` is taken from its lower side, so it
/// is certified to fit, and a setback above it is refused, so none is built that is not
/// certified to fit (one up to the bracket's width, the corner's tolerance, above it may fit
/// and is refused all the same). This check is necessary, not sufficient:
/// the corner's later tests (the Setback's room, [`SetbackTooLongWhy::Room`]: its claim is never more than the far
/// claim here, so where the fit margin is at least its tolerance, the corner's, it refuses
/// nothing this passes; and where a far corner cuts a rail, [`SetbackTooLongWhy::PastRails`])
/// still run, after the Setback's overlap on its unclaimed edges (below).
///
/// The length is the edge curve's over its interval, certified to a bracket as wide as the
/// corner's tolerance ([`Curve::length_bound`], asked as the Setback's room asks it: the room
/// is held to that tolerance already, `fits` failing within it).
/// An edge at the corner with no curve is refused (a null pointer), never skipped. The first
/// refused corner, with its vertex.
///
/// At the Setback only its edges whose far end makes a claim are tested here (#13649): on an
/// edge whose far end makes none, a far corner may cut the edge's round short of its length,
/// which is not known before the far corners are placed, so that overlap is decided by
/// [`make_setback_topology`] and refused by [`build_setback_fill`], naming the lesser bound.
///
/// # Errors
/// Those of the topology queries and of the length brackets (a curve kind with no certified
/// length, or a bracket that cannot be as narrow as asked, each named); `NullPointer` for an
/// edge with no curve.
pub fn overlapping_setbacks(
    k: &Kernel,
    b: &Brep,
    corners: &[FilletCorner],
    fills: &[SetBackFill],
) -> Result<Option<(VertexId, SetbackRefusal)>> {
    for corner in corners {
        let Some(vtx) = corner.filleted_vertex() else {
            continue;
        };
        let d = asked_at(corners, fills, vtx);
        if !d.is_finite() || d <= 0.0 {
            continue;
        }
        let (largest, claimed) = overlap_largest(k, b, corners, fills, vtx, corner.approx_tol_3d)?;
        // at the Setback, refused here on an edge whose far end makes a claim, naming the
        // least over every edge
        let test = if corner.blend.is_some_and(BlendCorner::is_setback) {
            claimed
        } else {
            largest
        };
        // refused past what is certified to fit; built only where certified
        if d > test {
            return Ok(Some((vtx, overlap_refusal(vtx, d, largest))));
        }
    }
    Ok(None)
}

/// The largest setback asked at `vtx` that leaves every edge there some length past the far
/// end's claim ([`overlapping_setbacks`]), certified: the least over the edges of
/// `length - ease - far` less the fit margin, the length from its lower side, a bracket
/// `tol` wide. `corners` give the far ends' set setbacks where they have no fill (none read
/// where empty). With it, the least over the edges whose far end makes a claim
/// (`BIG_DOUBLE` where none does).
fn overlap_largest(
    k: &Kernel,
    b: &Brep,
    corners: &[FilletCorner],
    fills: &[SetBackFill],
    vtx: VertexId,
    tol: f64,
) -> Result<(f64, f64)> {
    let ease = ease_at(fills, vtx);
    let mut largest = BIG_DOUBLE;
    let mut claimed = BIG_DOUBLE;
    // the largest setback certified to fit: from the length's lower side (#3184)
    for e in vertex::edges(b, vtx, None)? {
        let curve =
            edge::evaluation_curve(b, e)?.ok_or_else(|| edge_without_curve(OP_TOPOLOGY, e))?;
        // a bracket as wide as the corner's tolerance, as the Setback's room asks it
        // (`set_backs`)
        let length = curve.length_bound(k, &edge::interval(b, e)?, tol)?;
        let far = match edge::other_vertex(b, e, Some(vtx))?.filter(|&f| f != vtx) {
            Some(f) => asked_at(corners, fills, f) + ease_at(fills, f),
            None => 0.0,
        };
        // the fit margin: a thousand of the edge's tolerances (the bound is open)
        let margin = 1000.0 * edge::tolerance(b, e)?;
        let fits = length.lower - ease - far - margin;
        largest = smin(largest, fits);
        if far > 0.0 {
            claimed = smin(claimed, fits);
        }
    }
    Ok((largest, claimed))
}

/// The refusal of a setback `d` asked at `vtx` that overlaps on an edge, naming `largest`
/// ([`overlap_largest`], [`SetbackTooLongWhy::Overlap`]).
fn overlap_refusal(vtx: VertexId, d: f64, largest: f64) -> SetbackRefusal {
    SetbackRefusal::no_room(
        format!(
            "Fillet Error: a setback of {} reaches past an edge at its corner, or the far end's claim on it: a setback of at most {} fits",
            fmt_g(d),
            fmt_g(largest)
        ),
        None,
    )
    .typed(BlendRefusal::SetbackTooLong {
        vertex: vtx,
        largest,
        why: SetbackTooLongWhy::Overlap,
    })
}

/// `SmFilletExecutive::GetSetBackFill`: the first fill asked at `vertex`.
#[must_use]
pub fn set_back_fill_of(fills: &[SetBackFill], vertex: VertexId) -> Option<SetBackFill> {
    fills.iter().find(|f| f.vertex == vertex).copied()
}

/// A Setback the corner does not build, with what it notes at its vertex (the fork's
/// `SetBackNotBuilt`: `SM_FILERR_CORNER_UNSUPPORTED`; or `SM_FILERR_NO_ROOM`), and the
/// setback that builds (`NoteFitSetBack`) where it notes one.
#[derive(Debug, Clone, PartialEq)]
pub struct SetbackRefusal {
    /// The error noted.
    pub error: FilletErrorType,
    /// Its reason.
    pub comment: String,
    /// `NoteFitSetBack(dSetBack)`: `Some` where the corner notes one.
    pub fit_setback: Option<f64>,
    /// Not the fork's: the refusal as data, where it is one of a setback asked for that
    /// stops short of the rails' crossing or does not fit on the corner's edges, of a corner
    /// that no setback is certified to build, or of a growth stopped by the rounds' rail
    /// reach with no certifying fill
    /// ([`BlendRefusal::SetbackTooShort`], [`BlendRefusal::SetbackTooLong`],
    /// [`BlendRefusal::SetbackUncertified`], [`BlendRefusal::SetbackUncertifiedWithinRails`]).
    pub refusal: Option<BlendRefusal>,
}

impl SetbackRefusal {
    /// `SetBackNotBuilt(cpWhy)`.
    fn not_built(why: impl Into<String>) -> Self {
        Self {
            error: FilletErrorType::CornerUnsupported,
            comment: why.into(),
            fit_setback: None,
            refusal: None,
        }
    }

    /// This refusal carrying `refusal` as data.
    const fn typed(mut self, refusal: BlendRefusal) -> Self {
        self.refusal = Some(refusal);
        self
    }

    /// `NoteError(.., SM_FILERR_NO_ROOM, cWhy)`.
    fn no_room(why: impl Into<String>, fit_setback: Option<f64>) -> Self {
        Self {
            error: FilletErrorType::NoRoom,
            comment: why.into(),
            fit_setback,
            refusal: None,
        }
    }

    /// [`Self::no_room`] at a corner that no setback is certified to build: it names none,
    /// and is [`BlendRefusal::SetbackUncertified`] as data at the corner's `vertex`.
    fn none_certified(
        comment: impl Into<String>,
        vertex: Option<VertexId>,
        why: SetbackUncertifiedWhy,
    ) -> Self {
        let refusal = Self::no_room(comment, Some(0.0));
        match vertex {
            Some(vertex) => refusal.typed(BlendRefusal::SetbackUncertified { vertex, why }),
            None => refusal,
        }
    }
}

/// `smos_Min`.
fn smin(a: f64, b: f64) -> f64 {
    if a < b {
        a
    } else {
        b
    }
}

/// `smos_Max`.
fn smax(a: f64, b: f64) -> f64 {
    if a > b {
        a
    } else {
        b
    }
}

/// `sm_SbAwayFrom`: the unit direction of `e` away from `vertex`, from its curve's end
/// tangent there.
fn away_from(k: &Kernel, b: &Brep, e: EdgeId, vertex: VertexId) -> Result<Vec3> {
    let curve = edge::curve(b, e)?.ok_or_else(|| edge_without_curve(OP_CLASSIFY, e))?;
    let ivl = edge::interval(b, e)?;
    let at_start = edge::start_vertex(b, e)? == Some(vertex);
    let pv = curve.evaluate(
        k,
        if at_start { ivl.min() } else { ivl.max() },
        1,
        true,
        true,
    )?;
    let d1 = pv
        .get(1)
        .copied()
        .ok_or_else(|| missing_defect(OP_CLASSIFY, WHY_DERIVATIVES))?;
    let away = if at_start { d1 } else { -d1 };
    away.unitize()
}

/// What `sm_SbCornerPlanes` finds of a corner whose faces are all planes.
struct CornerPlanes {
    /// `rvFaces`: face i between edges `i - 1` and `i`.
    faces: Vec<FaceId>,
    /// `rvPlanes`: their planes through the vertex, normals out of the material.
    planes: Vec<Face>,
    /// `rvEdges`: edge i between faces i and `i + 1`.
    edges: Vec<Edge>,
}

/// Not the fork's: the sense of the planar `face`'s surface normal out of the material, from
/// the body's topology: the face use of `face` that edge `e`'s loop edge use on the
/// material's side (its shell's region not void, as [`is_concave_edge`] takes it) lies in,
/// whose normal (the surface's, reversed where the face use is `Opposite`) points out of
/// the material (`IsConvexRadialSector`'s reading). `None` where no such edge use lies in
/// `face`.
fn material_sense(b: &Brep, face: FaceId, e: EdgeId) -> Result<Option<f64>> {
    for use_ in edge::edgeuses(b, e, None, None)? {
        if !eu1::is_loop_edgeuse(b, use_)? {
            continue;
        }
        let Some(fu) = eu1::faceuse(b, use_)? else {
            continue;
        };
        if eu1::faceuse_face(b, fu)? != Some(face) {
            continue;
        }
        let Some(shell) = eu1::shell(b, use_)? else {
            continue;
        };
        let Some(region) = eu1::shell_region(b, shell)? else {
            continue;
        };
        if b.region(region)?.is_void() != 0 {
            continue;
        }
        return Ok(Some(
            if eu1::faceuse_orientation(b, fu)? == OrientType::Opposite {
                -1.0
            } else {
                1.0
            },
        ));
    }
    Ok(None)
}

/// `sm_SbCornerPlanes`: the planes of a corner's faces with their normals out of the
/// material, and its edges for [`distances`]; `None` (`rbPlanes` FALSE) where a face is not
/// a plane (or its side is undecided). Not the fork's: each normal's sense is the face's own
/// out of the material ([`material_sense`]), so that a corner of mixed convexity (a step's
/// corner, whose face between its two convex edges has a reflex angle at the vertex) has its
/// planes as its faces are; the fork took it from the other edges' side of the face, which
/// holds only where every edge has one convexity.
fn corner_planes(
    k: &Kernel,
    b: &Brep,
    vtx: VertexId,
    all_eus: &[EdgeuseId],
    solvers: &dyn BallSolvers,
    tol: f64,
) -> Result<Option<CornerPlanes>> {
    let n = all_eus.len();
    let mut away = Vec::with_capacity(n);
    for &eu in all_eus {
        let e = eu1::edge(b, eu)?.ok_or_else(|| edge_use_without_edge(OP_CLASSIFY, eu))?;
        away.push(away_from(k, b, e, vtx)?);
    }
    let vpoint = vertex::point(b, vtx)?;
    let mut faces = Vec::with_capacity(n);
    let mut planes = Vec::with_capacity(n);
    for (i, &this) in all_eus.iter().enumerate() {
        let prev = all_eus.get((i + n - 1) % n).copied();
        let Some(face) = face_by_two_edgeuses(b, prev, Some(this), None)? else {
            return Ok(None);
        };
        let Some(surface) = face2::surface(b, face)? else {
            return Ok(None);
        };
        let planar = surface.is_planar(k, tol)?;
        if !planar.is_planar {
            return Ok(None);
        }
        // the surface's own normal (is_planar's is unsigned), turned out of the material
        let mid = face2::uv_domain(b, face)?.mid();
        let Ok(along) = surface
            .evaluate_normal(k, mid, Side::Right, Side::Right)?
            .unitize()
        else {
            return Ok(None);
        };
        let Ok(mut normal) = planar.normal.unitize() else {
            return Ok(None);
        };
        if normal.dot(along) < 0.0 {
            normal = -normal;
        }
        let e = eu1::edge(b, this)?.ok_or_else(|| edge_use_without_edge(OP_CLASSIFY, this))?;
        let Some(sense) = material_sense(b, face, e)? else {
            return Ok(None);
        };
        faces.push(face);
        planes.push(Face::plane(vpoint, normal * sense));
    }
    Ok(Some(CornerPlanes {
        faces,
        planes,
        edges: ring_edges(b, all_eus, &away, solvers)?,
    }))
}

/// The corner's edges as [`corner_planes`] and [`corner_quadrics`] find them: each ring
/// edge use's direction away from the vertex (`away`, one per edge use), its round's radius
/// (its solver's first offset), and the faces either side of it.
fn ring_edges(
    b: &Brep,
    all_eus: &[EdgeuseId],
    away: &[Vec3],
    solvers: &dyn BallSolvers,
) -> Result<Vec<Edge>> {
    let n = all_eus.len();
    let mut edges = Vec::with_capacity(n);
    for (i, (&eu, &away)) in all_eus.iter().zip(away).enumerate() {
        let id = solver_of_edgeuse_or_mate(b, eu, solvers)?
            .ok_or_else(|| ring_without_solver(OP_CLASSIFY, eu))?;
        let fs = solvers.solver(id)?;
        let s0 = fs
            .surface(0)?
            .ok_or_else(|| bad_setup(OP_CLASSIFY, FilletSetUp::SolverOffsetSurface, None))?;
        edges.push(Edge {
            away,
            radius: s0.surface.offset_distance().abs(),
            faces: [i, (i + 1) % n],
        });
    }
    Ok(edges)
}

/// `sm_SbQuadricFace` (the fork's 37c9e1d): a curved corner face as the fill sees it, its
/// natural quadric ([`BlendQuadric::from_surface`] at the middle of the face's uv domain);
/// `None` where it is no plane or natural quadric. Its side is settled by the caller
/// ([`corner_quadrics`]); its normal is left zero.
fn quadric_face(
    k: &Kernel,
    b: &Brep,
    face: FaceId,
    vpoint: Point3,
    tol: f64,
) -> Result<Option<Face>> {
    let surface =
        face2::surface(b, face)?.ok_or_else(|| face_without_surface(OP_CLASSIFY, face))?;
    let q = BlendQuadric::from_surface(k, surface, face2::uv_domain(b, face)?.mid(), tol)?;
    let zero = Vec3::new(0.0, 0.0, 0.0);
    let found = match q.kind {
        QuadricKind::Plane => Face::plane(vpoint, zero),
        QuadricKind::Cylinder => Face {
            point: q.point,
            normal: zero,
            kind: FaceKind::Cylinder,
            axis: q.dir,
            radius: q.radius,
            ..Face::default()
        },
        // the apex, the axis into the nappe
        QuadricKind::Cone => Face {
            point: q.point,
            normal: zero,
            kind: FaceKind::Cone,
            axis: q.dir,
            radius: 0.0,
            slope: det::tan(q.angle),
            ..Face::default()
        },
        QuadricKind::Sphere => Face {
            point: q.point,
            normal: zero,
            kind: FaceKind::Sphere,
            radius: q.radius,
            ..Face::default()
        },
        _ => return Ok(None),
    };
    Ok(Some(found))
}

/// `sm_SbCornerPlanes` with `pbCurved` (the fork's 37c9e1d): [`corner_planes`]'s, where a
/// face may also be a natural quadric ([`quadric_face`]): its normal out of the material at
/// the vertex, its side the material's (`+1` inside it, where that normal points away from
/// its axis or centre). `None` where a face is neither, a side is undecided, or no face is
/// curved (the corner is [`corner_planes`]'s then).
fn corner_quadrics(
    k: &Kernel,
    b: &Brep,
    vtx: VertexId,
    all_eus: &[EdgeuseId],
    solvers: &dyn BallSolvers,
    tol: f64,
    convex: bool,
) -> Result<Option<CornerPlanes>> {
    let n = all_eus.len();
    let mut away = Vec::with_capacity(n);
    for &eu in all_eus {
        let e = eu1::edge(b, eu)?.ok_or_else(|| edge_use_without_edge(OP_CLASSIFY, eu))?;
        away.push(away_from(k, b, e, vtx)?);
    }
    let vpoint = vertex::point(b, vtx)?;
    let mut faces = Vec::with_capacity(n);
    let mut planes = Vec::with_capacity(n);
    let mut curved = false;
    for (i, &this) in all_eus.iter().enumerate() {
        let prev = all_eus.get((i + n - 1) % n).copied();
        let Some(face) = face_by_two_edgeuses(b, prev, Some(this), None)? else {
            return Ok(None);
        };
        let Some(surface) = face2::surface(b, face)? else {
            return Ok(None);
        };
        let planar = surface.is_planar(k, tol)?;
        let mut quadric = None;
        let mut normal = if planar.is_planar {
            match planar.normal.unitize() {
                Ok(normal) => normal,
                Err(_) => return Ok(None),
            }
        } else {
            // a natural quadric: its normal at the vertex (its side settled below)
            let Some(found) = quadric_face(k, b, face, vpoint, tol)? else {
                return Ok(None);
            };
            let probe = Face { side: 1.0, ..found };
            let Ok(normal) = probe.distance(vpoint).1.unitize() else {
                return Ok(None);
            };
            quadric = Some(found);
            normal
        };
        // the other edges lie on the material's side of a convex corner's face, off it at
        // a concave one's
        let mut others = Vec3::new(0.0, 0.0, 0.0);
        for (j, &aj) in away.iter().enumerate() {
            if j != i && j != (i + n - 1) % n {
                others += aj;
            }
        }
        let side = normal.dot(others);
        if side.abs() <= EFF_ZERO {
            return Ok(None);
        }
        let flip = (side > 0.0) == convex;
        if flip {
            normal = -normal;
        }
        faces.push(face);
        planes.push(match quadric {
            // the material inside the quadric (+1) where the normal out of it points away
            // from its axis
            Some(found) => {
                curved = true;
                Face {
                    normal,
                    side: if flip { -1.0 } else { 1.0 },
                    ..found
                }
            }
            None => Face::plane(vpoint, normal),
        });
    }
    if !curved {
        return Ok(None);
    }
    Ok(Some(CornerPlanes {
        faces,
        planes,
        edges: ring_edges(b, all_eus, &away, solvers)?,
    }))
}

/// The corner's faces as the fill sees them: [`corner_planes`]'s where every face is a
/// plane, else [`corner_quadrics`]'s (`true` with them: the corner is beside a curved face).
#[allow(clippy::too_many_arguments)]
fn corner_faces(
    k: &Kernel,
    b: &Brep,
    vtx: VertexId,
    all_eus: &[EdgeuseId],
    solvers: &dyn BallSolvers,
    tol: f64,
    convex: bool,
) -> Result<Option<(CornerPlanes, bool)>> {
    if let Some(planes) = corner_planes(k, b, vtx, all_eus, solvers, tol)? {
        return Ok(Some((planes, false)));
    }
    Ok(corner_quadrics(k, b, vtx, all_eus, solvers, tol, convex)?.map(|q| (q, true)))
}

/// `sm_SbAlongEdge` (the fork's 37c9e1d): how far along `e` from `vertex` the plane square
/// to it holds `c` (Newton on the edge's parameter from the vertex, clamped to its interval,
/// at most 60 steps, to `1e-3` of `tol`), as the edge's arc length from the vertex.
fn along_edge(
    k: &Kernel,
    b: &Brep,
    e: EdgeId,
    vertex: VertexId,
    c: Point3,
    tol: f64,
) -> Result<Option<f64>> {
    // the curve as its edge's (its length's cache at the edge's tolerance, as the fork's
    // pEdge->GetCurve() reads it through its owner)
    let curve = edge::evaluation_curve(b, e)?.ok_or_else(|| edge_without_curve(OP_TOPOLOGY, e))?;
    let ivl = edge::interval(b, e)?;
    let from_start = edge::start_vertex(b, e)? == Some(vertex);
    let t0 = if from_start { ivl.min() } else { ivl.max() };
    let mut t = t0;
    for _ in 0..60 {
        let d = curve.evaluate(k, t, 2, true, true)?;
        let (Some(&d0), Some(&d1), Some(&d2)) = (d.first(), d.get(1), d.get(2)) else {
            return Err(missing_defect(OP_TOPOLOGY, WHY_DERIVATIVES));
        };
        let w = c - d0;
        let f = w.dot(d1);
        let df = -d1.dot(d1) + w.dot(d2);
        if df.is_nan() || df.abs() <= 0.0 {
            return Ok(None);
        }
        let step = f / df;
        t -= step;
        t = smax(ivl.min(), smin(ivl.max(), t));
        if step.abs() * d1.length() <= 1.0e-3 * tol {
            break;
        }
    }
    if (t - t0).abs() == 0.0 {
        return Ok(Some(0.0));
    }
    Ok(Some(curve.length(
        k,
        &Extent1d::from_min_max(smin(t, t0), smax(t, t0)),
        1.0e-3 * tol,
    )?))
}

/// The determinant of a 3 by 3 matrix, by its first row (the fork's own expansion).
fn det3(m: &[[f64; 3]; 3]) -> f64 {
    let [[a, b, c], [d, e, f], [g, h, i]] = *m;
    a * (e * i - f * h) - b * (d * i - f * g) + c * (d * h - e * g)
}

/// `sm_SbCurvedLeast` (the fork's 37c9e1d): the least setbacks at a corner beside curved
/// faces. On each face i, where the rails of the two rounds beside it cross: the point P of
/// the face whose ball centres `P - s r n(P)` (s `+1` at a convex corner, `-1` at a concave
/// one) lie at r from each round's other face (Newton on the faces' closed-form distances,
/// their Jacobian by central differences, at most 60 steps, to `1e-13` of the corner's size:
/// its radii, and its distance from the origin, which the distances' rounding grows with);
/// as far along each round's edge as the plane square to it through that ball's centre
/// ([`along_edge`]). Each edge the farther of its two faces'. `None` where a crossing is not
/// found (no convergence, a singular Jacobian, an edge with no Newton step).
#[allow(clippy::too_many_arguments)]
fn curved_least(
    k: &Kernel,
    b: &Brep,
    vtx: VertexId,
    all_eus: &[EdgeuseId],
    faces: &[Face],
    radii: &[f64],
    convex: bool,
    tol: f64,
) -> Result<Option<Vec<f64>>> {
    let nul = || missing_defect(OP_TOPOLOGY, WHY_PER_EDGE);
    let n = all_eus.len();
    let mut least = vec![0.0; n];
    let s = if convex { 1.0 } else { -1.0 };
    let vpoint = vertex::point(b, vtx)?;
    for i in 0..n {
        // the rounds beside face i: edge a (faces a, i), edge b (faces i, i + 1)
        let (ea, eb) = ((i + n - 1) % n, i);
        let fi = faces.get(i).ok_or_else(nul)?;
        let fa = faces.get(ea).ok_or_else(nul)?;
        let fb = faces.get((i + 1) % n).ok_or_else(nul)?;
        let ra = radii.get(ea).copied().ok_or_else(nul)?;
        let rb = radii.get(eb).copied().ok_or_else(nul)?;
        let residual = |p: Point3| -> ([f64; 3], Point3, Point3) {
            let (d, normal) = fi.distance(p);
            let ca = p - normal * (s * ra);
            let cb = p - normal * (s * rb);
            (
                [d, fa.distance(ca).0 + s * ra, fb.distance(cb).0 + s * rb],
                ca,
                cb,
            )
        };
        let mut p = vpoint;
        let scale = smax(1.0, smax(ra, rb));
        // the residuals are distances computed from world coordinates: their rounding grows
        // with the corner's distance from the origin, not with its radii alone
        let mut size = smax(scale, vpoint.length());
        for f in [fi, fa, fb] {
            size = smax(size, f.point.length());
        }
        let mut done = None;
        for _ in 0..60 {
            let (f, ca, cb) = residual(p);
            if f[0].abs() + f[1].abs() + f[2].abs() <= 1.0e-13 * size {
                done = Some((ca, cb));
                break;
            }
            // the Jacobian by central differences of the closed-form distances
            let mut jac = [[0.0; 3]; 3];
            let h = 1.0e-6 * scale;
            for kk in 0..3 {
                let mut dv = Vec3::new(0.0, 0.0, 0.0);
                match kk {
                    0 => dv.x = h,
                    1 => dv.y = h,
                    _ => dv.z = h,
                }
                let (fp, _, _) = residual(p + dv);
                let (fm, _, _) = residual(p - dv);
                for (row, (&a, &bm)) in jac.iter_mut().zip(fp.iter().zip(&fm)) {
                    if let Some(slot) = row.get_mut(kk) {
                        *slot = (a - bm) / (2.0 * h);
                    }
                }
            }
            let det = det3(&jac);
            if det.is_nan() || det.abs() <= EFF_ZERO {
                return Ok(None);
            }
            let mut x = [0.0; 3];
            for (kk, xk) in x.iter_mut().enumerate() {
                let mut m = jac;
                for (row, &fr) in m.iter_mut().zip(&f) {
                    if let Some(slot) = row.get_mut(kk) {
                        *slot = fr;
                    }
                }
                *xk = det3(&m) / det;
            }
            let [x0, x1, x2] = x;
            p -= Vec3::new(x0, x1, x2);
        }
        let Some((ca, cb)) = done else {
            return Ok(None);
        };
        let ring_edge = |at: usize| -> Result<EdgeId> {
            let eu = *all_eus.get(at).ok_or_else(nul)?;
            eu1::edge(b, eu)?.ok_or_else(|| edge_use_without_edge(OP_TOPOLOGY, eu))
        };
        let (edge_a, edge_b) = (ring_edge(ea)?, ring_edge(eb)?);

        let (Some(da), Some(db)) = (
            along_edge(k, b, edge_a, vtx, ca, tol)?,
            along_edge(k, b, edge_b, vtx, cb, tol)?,
        ) else {
            return Ok(None);
        };
        let la = least.get_mut(ea).ok_or_else(nul)?;
        *la = smax(*la, da);
        let lb = least.get_mut(eb).ok_or_else(nul)?;
        *lb = smax(*lb, db);
    }
    Ok(Some(least))
}

/// `sm_SbEdgeBlended`: whether `e` is blended by the executive (any of its edge uses has a
/// solver).
fn edge_blended(b: &Brep, e: EdgeId, solvers: &dyn BallSolvers) -> Result<bool> {
    let mut eu = edge::primary_edgeuse(b, e)?;
    for _ in 0..2 {
        let Some(this) = eu else {
            break;
        };
        if solvers.solver_of_edgeuse(this)?.is_some() {
            return Ok(true);
        }
        if let Some(mate) = eu1::mate(b, this)? {
            if solvers.solver_of_edgeuse(mate)?.is_some() {
                return Ok(true);
            }
        }
        eu = eu1::radial(b, this)?;
    }
    Ok(false)
}

/// What `sm_SbSetBacks` works out.
struct SetBacks {
    /// `rvSetBacks`.
    setbacks: Vec<f64>,
    /// Not the fork (#13649): the rule's setbacks, also where one is asked.
    rule: Vec<f64>,
    /// `rvLeast`.
    least: Vec<f64>,
    /// `rvRoom`.
    room: Vec<f64>,
    /// `rbFits`.
    fits: bool,
    /// `rbShort`.
    short: bool,
    /// `rdLargest`.
    largest: f64,
}

/// `sm_SbSetBacks`: the corner's setbacks (owner, 2026-11-01). Each edge's room: its
/// length (beside a curved face its arc length, as its setbacks are), less the far end's claim: an asked-for setback with its ease there, or, where the
/// far end is itself a vertex whose three or more edges are all blended (a corner that may
/// set back too), half the edge. Asked for: the asked setback on every edge, refused (`fits`
/// false) unless it and its ease lie below every room, `largest` then the largest that fits
/// (the least room less the ease). Beside a curved face the length is certified, a bracket
/// ([`Curve::length_bound`], #3184), and the rooms take its lower side, so a setback is held
/// within a room it is certified to fit; and below an edge's contact-line minimum (`short`). Else
/// the rule's ([`distances`]), each shrunk to its room less a quarter of its radius where
/// longer, as long as that is at or above its minimum (`fits` false where not: the rounds
/// beside an edge cross past its room, an overflow). `Err(reason)` where [`distances`]
/// refuses. Beside a curved face (`curved`; the fork's 37c9e1d): the least setbacks where
/// the rails cross on the faces as they are ([`curved_least`], refused where they cannot be
/// found), and the rule's `max(1.5 r, least + 0.25 r)` from them ([`distances`]'s rule).
#[allow(clippy::too_many_arguments)]
fn set_backs(
    k: &Kernel,
    b: &Brep,
    vtx: VertexId,
    all_eus: &[EdgeuseId],
    solvers: &dyn BallSolvers,
    fills: &[SetBackFill],
    planes: &[Face],
    edges: &[Edge],
    tol: f64,
    curved: bool,
    convex: bool,
) -> Result<core::result::Result<SetBacks, Option<&'static str>>> {
    let nul = || missing_defect(OP_TOPOLOGY, WHY_PER_EDGE);
    let n = all_eus.len();
    let (mut setbacks, least) = if curved {
        let radii: Vec<f64> = edges.iter().map(|e| e.radius).collect();
        let Some(least) = curved_least(k, b, vtx, all_eus, planes, &radii, convex, tol)? else {
            return Ok(Err(Some(
                "Fillet Error: where the rails of the rounds at a setback corner cross on its curved faces cannot be found",
            )));
        };
        let setbacks = least
            .iter()
            .zip(&radii)
            .map(|(&l, &r)| smax(1.5 * r, l + 0.25 * r))
            .collect();
        (setbacks, least)
    } else {
        match distances(planes, edges) {
            Ok(rule) => (rule.setbacks, rule.least),
            Err(refusal) => return Ok(Err(refusal.reason)),
        }
    };
    let rule = setbacks.clone();
    let asked = set_back_fill_of(fills, vtx);
    let mut room = vec![0.0; n];
    let mut fits = true;
    let mut short = false;
    let mut largest = BIG_DOUBLE;
    for (i, &eu) in all_eus.iter().enumerate() {
        let e = eu1::edge(b, eu)?.ok_or_else(|| edge_use_without_edge(OP_TOPOLOGY, eu))?;
        // the edge's length as a certified bracket, its lower side the room's length: a
        // setback is built only where it is certified to fit (#3184)
        let bracket = if curved {
            // beside a curved face the edges may be arcs: the setbacks are lengths along
            // them (along_edge, CalcSetBackVert), and so is the room they are held within
            let curve =
                edge::evaluation_curve(b, e)?.ok_or_else(|| edge_without_curve(OP_TOPOLOGY, e))?;
            curve.length_bound(k, &edge::interval(b, e)?, tol)?
        } else {
            let no_vertex = || {
                bad_input(
                    OP_TOPOLOGY,
                    CornerInput::EdgeWithoutVertex,
                    Some(EntityRef::Edge(e)),
                )
            };
            let start = edge::start_vertex(b, e)?.ok_or_else(no_vertex)?;
            let end = edge::end_vertex(b, e)?.ok_or_else(no_vertex)?;

            let chord = vertex::point(b, start)?.distance(vertex::point(b, end)?);
            Bracket {
                lower: chord,
                upper: chord,
            }
        };
        // the room certified: from the length's lower side (a setback is held within it)
        let length = bracket.lower;
        let far = edge::other_vertex(b, e, Some(vtx))?.filter(|&f| f != vtx);
        let mut claim = 0.0;
        if let Some(ff) = far.and_then(|f| set_back_fill_of(fills, f)) {
            claim = ff.setback + ff.ease;
        } else if let Some(far) = far.filter(|_| asked.is_none()) {
            let far_edges = vertex::edges(b, far, None)?;
            let mut all = far_edges.len() >= 3;
            for &fe in &far_edges {
                if !all {
                    break;
                }
                all = edge_blended(b, fe, solvers)?;
            }
            if all {
                claim = 0.5 * length;
            }
        }
        let r = length - claim;
        *room.get_mut(i).ok_or_else(nul)? = r;
        let least_i = least.get(i).copied().ok_or_else(nul)?;
        let radius_i = edges.get(i).ok_or_else(nul)?.radius;
        let sb = setbacks.get_mut(i).ok_or_else(nul)?;
        if let Some(a) = asked {
            largest = smin(largest, r - a.ease);
            if a.setback + a.ease >= r - tol {
                fits = false;
            }
            // planar, the least is where the rails cross (`distances`' closed form, to its
            // rounding), and a setback there leaves no corner region between them: it must be
            // past it (`past_crossing`)
            if a.setback < least_i - tol || (!curved && a.setback < past_crossing(least_i)) {
                short = true;
            }
            *sb = a.setback;
        } else {
            let fit = r - 0.25 * radius_i;
            if *sb > fit {
                *sb = fit;
            }
            if *sb < least_i {
                fits = false;
            }
        }
    }
    Ok(Ok(SetBacks {
        setbacks,
        rule,
        least,
        room,
        fits,
        short,
        largest,
    }))
}

/// How many times the rule's setback a corner between rounds with a lead-in goes back along its
/// edges, where they have the room (not the fork's). The fill turns the three rounds into each
/// other over the length the setback gives it: at the rule's 1.5 times the ball's radius the fill
/// of a box's corner hollows beside its middle (a curvature of -0.06 / r, r the rounds' own
/// radius) and is tightest at 0.81 r, where the rounds are at 0.85 r. Both fall away as it goes
/// back: at 1.3 times the rule's, 1.95 times the ball's radius, the hollow is under 0.03 / r and
/// the tightest over 0.83 r.
const LEAD_IN_GROWTH: f64 = 1.3;

/// Whether every round at the corner (`eus`, its ring) is the section with a lead-in
/// ([`WedgeRule::SharedMiddle`]).
fn lead_in_rounds(b: &Brep, eus: &[EdgeuseId], solvers: &dyn BallSolvers) -> Result<bool> {
    for &eu in eus {
        let id = solver_of_edgeuse_or_mate(b, eu, solvers)?
            .ok_or_else(|| ring_without_solver(OP_TOPOLOGY, eu))?;
        let lead_in = match &solvers.solver(id)?.fsg {
            Some(FilletSurfaceGenerator::GnSection(g)) => {
                matches!(
                    WedgeRule::of(g.thumbweight),
                    Some(WedgeRule::SharedMiddle { .. })
                )
            }
            _ => false,
        };
        if !lead_in {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The rule's `setbacks` taken [`LEAD_IN_GROWTH`] times as far back, or as much of that way as
/// every edge has room for (`room` less a quarter of its radius, as the rule's are held,
/// [`set_backs`]): all by one share of it, so that a corner alike along its edges stays so where
/// one of them is shorter. A setback the room already holds to less than the rule's leaves no
/// share, and all as they are.
fn go_further_back(setbacks: &mut [f64], room: &[f64], radii: &[f64]) {
    let mut share = 1.0;
    for ((&s, &w), &r) in setbacks.iter().zip(room).zip(radii) {
        let further = (LEAD_IN_GROWTH - 1.0) * s;
        let left = smax(0.0, w - 0.25 * r - s);
        if left < further {
            share = smin(share, left / further);
        }
    }
    for s in setbacks {
        *s += share * (LEAD_IN_GROWTH - 1.0) * *s;
    }
}

/// `SmBlendCorner::ClassifySetBack` (the fork's 61547af): whether the corner of a filleted
/// vertex where every edge is blended (`solver_eus`, `all_eus`, three or more) is a Setback:
/// every face there a plane, every edge a straight line (or, solidcore#2343 from the fork's
/// 37c9e1d, a face a natural quadric, any edges, every blend a constant circular round, the
/// fill G1), no two edges tangent, all of one
/// convexity, each blend a constant round of one radius (`SM_FSG_CIRCULAR`) or the
/// curvature-continuous section (`SM_FSG_BLEND_CURVE`), and either set back on request
/// (`fills`, `GetSetBackFill`), or G2 (curvature-continuous sections), or rounds of unequal
/// radii, which no one ball touches. Equal circular rounds stay where they were
/// ([`BlendCornerEvent::None`]). The fill's order with it: 2 for curvature-continuous
/// sections or a setback with an ease, else 1.
///
/// Not the fork (solidcore#2933): a fill asked at the vertex may be its mark's
/// (`AddSetBackVertex`, the distance and ease set on the made corner with `SetSetBackDist`
/// and `SetEaseDist`), which the session reads as one when the corners are filleted: three
/// equal rounds there are then the Setback with its certified fill, not the N x N corner's
/// `N_FillNSidedHole` patch, beside a curved face as between planes.
///
/// # Errors
///
/// [`SolidError::null_pointer`] where a ring edge use has no solver or one no offset surface
/// (`NER`); those of the queries.
#[allow(clippy::too_many_arguments)]
pub fn classify_setback(
    k: &Kernel,
    b: &mut Brep,
    vtx: VertexId,
    solver_eus: &[EdgeuseId],
    all_eus: &[EdgeuseId],
    solvers: &dyn BallSolvers,
    tangency_tol_deg: f64,
    fills: &[SetBackFill],
) -> Result<SetbackClass> {
    let offset_missing = || bad_setup(OP_CLASSIFY, FilletSetUp::SolverOffsetSurface, None);
    let none = Ok(SetbackClass {
        event: BlendCornerEvent::None,
        order: 1,
    });
    let n = all_eus.len();
    if n < 3 || solver_eus.len() != n {
        return none;
    }

    // the blends: constant rounds of one radius across, or curvature-continuous sections
    let mut tol = BIG_DOUBLE;
    let mut min_r = BIG_DOUBLE;
    let mut max_r = 0.0;
    let mut kind = FilletSurfaceGeneratorType::Unknown;
    let mut one_kind = true;
    for (i, &eu) in all_eus.iter().enumerate() {
        let id = solver_of_edgeuse_or_mate(b, eu, solvers)?
            .ok_or_else(|| ring_without_solver(OP_CLASSIFY, eu))?;
        let fs = solvers.solver(id)?;
        let this = fs
            .fsg
            .as_ref()
            .ok_or_else(|| bad_setup(OP_CLASSIFY, FilletSetUp::SurfaceGenerator, None))?
            .fillet_surface_generator_type();
        if (this != FilletSurfaceGeneratorType::Circular
            && this != FilletSurfaceGeneratorType::BlendCurve)
            || solvers.solver_type(id)? != FilletSolverType::ConstRadius
            || solvers.offset_radii_can_change(id)?
        {
            return none;
        }
        if i > 0 && this != kind {
            one_kind = false;
        }
        kind = this;
        let r0 = fs
            .surface(0)?
            .ok_or_else(offset_missing)?
            .surface
            .offset_distance()
            .abs();
        let r1 = fs
            .surface(1)?
            .ok_or_else(offset_missing)?
            .surface
            .offset_distance()
            .abs();
        tol = smin(tol, fs.approx_tol_3d);
        if (r0 - r1).abs() > fs.approx_tol_3d {
            return none;
        }
        min_r = smin(min_r, r0);
        max_r = smax(max_r, r0);
    }

    // the edges: no two tangent at the vertex; straight between planes (beside a curved
    // face, any edge); of one convexity, or mixed (convex and concave edges at one vertex)
    let mut concave0 = false;
    let mut mixed = false;
    let mut straight = true;
    for (i, &eu) in all_eus.iter().enumerate() {
        let e = eu1::edge(b, eu)?.ok_or_else(|| edge_use_without_edge(OP_CLASSIFY, eu))?;
        let Some(curve) = edge::curve(b, e)? else {
            return none;
        };
        if curve.is_line(k, 10, tol)?.is_none() {
            straight = false;
        }
        let concave = is_concave_edge(k, b, e)?;
        if i == 0 {
            concave0 = concave;
        } else if concave != concave0 {
            mixed = true;
        }
        for &other in all_eus.iter().skip(i + 1) {
            let oe = eu1::edge(b, other)?;
            if test_g1_continuity(k, b, Some(vtx), Some(e), oe, tangency_tol_deg)?.0 {
                return none;
            }
        }
    }

    // the faces: planes, or natural quadrics (solidcore#2343, the fork's 37c9e1d)
    let Some((_, curved)) = corner_faces(k, b, vtx, all_eus, solvers, tol, !concave0)? else {
        return none;
    };
    if !curved && !straight {
        return none;
    }
    // beside a curved face only the G1 fill of constant circular rounds (smlib#85)
    if curved && (kind != FilletSurfaceGeneratorType::Circular || !one_kind) {
        return none;
    }
    let asked = set_back_fill_of(fills, vtx);
    if asked.is_none() && !one_kind {
        return none;
    }
    // a corner left open (`open`) is the Setback's hole: its fill is built uncertified and
    // left out by the caller (the fork's ef57570). Beside a curved face the open hole's
    // spring curves (parabolas tangent to straight rails on planes) are not defined: such a
    // corner keeps the patch its caller removes, as before.
    if curved && asked.is_some_and(|a| a.open) {
        return none;
    }
    let g2 = one_kind && kind == FilletSurfaceGeneratorType::BlendCurve;
    // three rounds of one radius meet a common ball (the Ball): not a setback unless asked.
    // Four or more meet one only where every face's offset passes through one point
    // (ClassifyBall, first); elsewhere they are set back (smlib#125 278bf77).
    if asked.is_none() && !g2 && max_r - min_r <= tol && n == 3 {
        return none;
    }
    // (setbacks that do not fit are the Setback's to refuse, or the overflow's:
    // MakeSetBackTopology)
    let order = if g2 || asked.is_some_and(|a| a.ease > 0.0) {
        2
    } else {
        1
    };
    if curved && order != 1 {
        return Ok(SetbackClass {
            event: BlendCornerEvent::None,
            order,
        });
    }
    // a corner of mixed convexity is the order-2 fill's between planes: its saddle is
    // certified by its normal (fill_hole) and kept off the faces by their kept regions
    // (containment_kept). The G1 fill is certified convex (or no more concave than its
    // faces) and so takes no saddle; beside a curved face the kept regions have no test yet.
    if mixed && (order != 2 || curved) {
        return none;
    }
    Ok(SetbackClass {
        event: BlendCornerEvent::Setback,
        order,
    })
}

/// What the Setback's topology operates on besides the corner itself.
pub struct SetbackTopologyEnv<'a> {
    /// The executive's kernel.
    pub k: &'a Kernel,
    /// The target whose edge uses the corner stores.
    pub target: &'a mut Brep,
    /// The executive's pseudo-B-rep.
    pub pseudo: &'a mut FilletBrep,
    /// This corner's identity in the executive's corner store.
    pub corner: FilletCornerId,
    /// The executive's solvers.
    pub solvers: &'a dyn BallSolvers,
    /// The executive's set-back fills (`m_vSetBackFills`).
    pub fills: &'a [SetBackFill],
}

impl std::fmt::Debug for SetbackTopologyEnv<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SetbackTopologyEnv")
            .field("corner", &self.corner)
            .finish_non_exhaustive()
    }
}

/// The corner's lookup for the pseudo B-rep's rail edge uses.
fn lookup(corner: FilletCornerId, this: &FilletCorner) -> CornerLookup<'_> {
    CornerLookup {
        this: Some((Some(corner), this)),
        ..Default::default()
    }
}

/// `SmBlendCorner::MakeSetBackTopology` (the fork's 61547af, 1506e2f, f1d81f4): the
/// Setback's setbacks and topology (module docs). The setbacks are those asked for, each at
/// least where the rails beside its edge cross it, or else the owner's rule, grown for a G1
/// fill to the least scale that certifies it convex (within each edge's room); each with
/// its ease must fit on its edge. `Ok(Err(refusal))` where the corner refuses, with what it
/// notes.
///
/// # Errors
///
/// `SM_ERR` for a corner that is not a Setback of three or more ring edge uses;
/// [`SolidError::null_pointer`] where the fork dereferences missing topology (`NER`); those
/// of the pseudo B-rep's construction.
#[allow(clippy::too_many_lines)] // the fork's one function
pub fn make_setback_topology(
    corner: &mut FilletCorner,
    env: SetbackTopologyEnv<'_>,
) -> Result<core::result::Result<(), SetbackRefusal>> {
    let SetbackTopologyEnv {
        k,
        target,
        pseudo,
        corner: corner_id,
        solvers,
        fills,
    } = env;
    let nul = || missing_defect(OP_TOPOLOGY, WHY_PER_EDGE);
    let ring_not_set = || bad_input(OP_TOPOLOGY, CornerInput::RingNotSet, None);
    let all = corner.all_eus.clone().ok_or_else(ring_not_set)?;
    let solver_eus = corner.solver_eus.clone().ok_or_else(ring_not_set)?;
    let n = all.len();
    let Some(&first_eu) = all.first().filter(|_| n >= 3 && solver_eus.len() == n) else {
        return Err(bad_input(OP_TOPOLOGY, CornerInput::TopologyMismatch, None));
    };
    let vtx = corner
        .vertex
        .ok_or_else(|| bad_setup(OP_TOPOLOGY, FilletSetUp::CornerVertex, None))?;
    let tol = corner.approx_tol_3d;
    let mut sb = corner.setback.clone().ok_or_else(|| {
        corner_input(OP_TOPOLOGY, CornerInput::EventNotSet, None)
            .with_status(SM_ERR)
            .into_error()
    })?;

    let first =
        eu1::edge(target, first_eu)?.ok_or_else(|| edge_use_without_edge(OP_TOPOLOGY, first_eu))?;
    let concave = is_concave_edge(k, target, first)?;
    sb.convex = !concave;
    let Some((planes, curved)) = corner_faces(k, target, vtx, &all, solvers, tol, sb.convex)?
    else {
        // ClassifySetBack found them
        return Err(bad_input(
            OP_TOPOLOGY,
            CornerInput::FaceNotAsClassified,
            None,
        ));
    };

    // the setbacks. Where the rule's do not fit (the rounds beside an edge cross past its
    // room) the blends overflow their faces: the executive's overflow comes first, and the
    // corner, made meanwhile with each setback at half its room (only so that its vertices
    // can be placed), refuses in BuildSetBackFill if it is ever built.
    //
    // An asked setback that overlaps on an edge whose far end makes no claim (#13649;
    // `overlapping_setbacks` leaves those to this) is refused once the far corners' cuts on
    // the rounds' rails are seen (build_setback_fill), naming the lesser bound. The corner is
    // made meanwhile at the rule's setbacks, each held to half its room, only so that its
    // vertices can be placed. Where the rule's cannot be found, it is refused here as the
    // overlap.
    let asked = set_back_fill_of(fills, vtx);
    let asked_overlap = match asked {
        Some(a) => Some(overlap_largest(k, target, &[], fills, vtx, tol)?.0)
            .filter(|&over| a.setback > over),
        None => None,
    };
    let found = set_backs(
        k,
        target,
        vtx,
        &all,
        solvers,
        fills,
        &planes.planes,
        &planes.edges,
        tol,
        curved,
        sb.convex,
    )?;
    let SetBacks {
        setbacks: mut sbs,
        rule,
        least,
        room,
        fits,
        short,
        largest,
    } = match found {
        Ok(found) => found,
        Err(why) => {
            if let (Some(a), Some(over)) = (asked, asked_overlap) {
                return Ok(Err(overlap_refusal(vtx, a.setback, over)));
            }
            return Ok(Err(SetbackRefusal::not_built(why.unwrap_or(
                "Fillet Error: the corner's setbacks cannot be found",
            ))));
        }
    };
    // rounds with a lead-in go back further than the rule's where their edges have the room
    if asked.is_none()
        && fits
        && sb.fill_order == 2
        && !curved
        && lead_in_rounds(target, &all, solvers)?
    {
        let radii: Vec<f64> = planes.edges.iter().map(|e| e.radius).collect();
        go_further_back(&mut sbs, &room, &radii);
    }
    if asked_overlap.is_some() {
        for ((s, &r), &w) in sbs.iter_mut().zip(&rule).zip(&room) {
            *s = smin(r, 0.5 * w);
        }
    }
    if let Some(a) = asked.filter(|_| asked_overlap.is_none()) {
        if !fits {
            return Ok(Err(setback_too_long(
                a,
                vtx,
                largest,
                "does not fit on the corner's edges",
                SetbackTooLongWhy::Room,
            )));
        }
        if short {
            let mut most = 0.0;
            for &l in &least {
                most = smax(most, l);
            }
            return Ok(Err(SetbackRefusal::not_built(format!(
                "Fillet Error: a setback of {} does not reach past where the rails of the rounds beside an edge cross it, {} from the vertex",
                fmt_g(a.setback),
                fmt_g(most)
            ))
            .typed(BlendRefusal::SetbackTooShort {
                vertex: vtx,
                least: most,
                why: SetbackTooShortWhy::RailsCross,
            })));
        }
        corner.ease_dist = a.ease;
    }
    sb.overflows = !fits && asked_overlap.is_none();
    sb.asked_overlap = asked_overlap;
    sb.room.clone_from(&room);
    sb.least.clone_from(&least);
    // a G1 fill is taken only certified convex: the least scale of the setbacks at which it
    // is (CertifiedScale). The rule's grow to it, each held at its room less the rule's
    // quarter radius (the others growing on); refused, naming them, where none within the
    // rooms certifies. One asked for that is too short is made at the grown setbacks and
    // refused once their fill on the real rounds names the setback that builds
    // (`SetbackCorner::model_named`); where that one does not fit with its ease, refused
    // here, naming none. Beside a curved
    // face they grow with the real rounds instead (build_setback_fill). A corner left open
    // is not filled: its fill is not certified, nor its setbacks grown (the fork's ef57570).
    if sb.fill_order == 1
        && !sb.overflows
        && asked_overlap.is_none()
        && !curved
        && !asked.is_some_and(|a| a.open)
    {
        let mut most = vec![0.0; n];
        for (i, m) in most.iter_mut().enumerate() {
            *m = if asked.is_some() {
                BIG_DOUBLE
            } else {
                smax(
                    sbs.get(i).copied().ok_or_else(nul)?,
                    room.get(i).copied().ok_or_else(nul)?
                        - 0.25 * planes.edges.get(i).ok_or_else(nul)?.radius,
                )
            };
        }
        let scale = match certified_scale(k, &planes.planes, &planes.edges, &sbs, Some(&most)) {
            Ok(scale) => scale,
            Err(refusal) => {
                return Ok(Err(SetbackRefusal::not_built(refusal.reason.unwrap_or(
                    "Fillet Error: the setback corner's convex fill cannot be sized",
                ))))
            }
        };
        if scale.scale == 0.0 {
            let why = if let Some(a) = asked {
                format!(
                    "Fillet Error: no setback up to twice {} keeps the setback corner's fill convex",
                    fmt_g(a.setback)
                )
            } else {
                let list: Vec<String> = most.iter().map(|&m| fmt_g(m)).collect();
                format!(
                    "Fillet Error: no setbacks within the corner's edges keep its fill convex (the most that fit: {})",
                    list.join(", ")
                )
            };
            return Ok(Err(SetbackRefusal::none_certified(
                why,
                Some(vtx),
                SetbackUncertifiedWhy::ConvexFill,
            )));
        }
        if let Some(a) = asked.filter(|_| scale.scale > 1.0) {
            let mut fits_room = true;
            for &r in &room {
                if scale.scale * a.setback + corner.ease_dist >= r {
                    fits_room = false;
                }
            }
            // none that would build fits: refused here, naming none
            if !fits_room {
                return Ok(Err(SetbackRefusal::none_certified(
                    format!(
                        "Fillet Error: a setback of {} is too short for the setback corner's fill to stay convex, and the {} that would be does not fit on its edges",
                        fmt_g(a.setback),
                        fmt_g(scale.scale * a.setback)
                    ),
                    Some(vtx),
                    SetbackUncertifiedWhy::PastRoom,
                )));
            }
            // the corner is made at the grown setbacks, and refused once their fill on the
            // real rounds names the setback that builds (`build_setback_fill`): the model's
            // certificate alone named setbacks the real fill is not certified at (the r5 box
            // corner's 5.935005935, asked 5.000005)
            sb.model_named = Some(a.setback);
        }
        for (s, &m) in sbs.iter_mut().zip(&most) {
            *s = smin(scale.scale * *s, m);
        }
    }
    if sb.overflows {
        for (s, &r) in sbs.iter_mut().zip(&room) {
            *s = 0.5 * r;
        }
    }
    corner.set_back_dist = 0.0;
    for &s in &sbs {
        corner.set_back_dist = smax(corner.set_back_dist, s);
    }
    sb.setbacks = sbs;
    corner.setback = Some(sb);

    // the vertices: per face, M (the blend before's rail end), B (the base point), S (the
    // blend after's)
    let mut solver_ids = Vec::with_capacity(n);
    let mut geoms: Vec<FilletGeomId> = Vec::with_capacity(n);
    for &eu in &all {
        let id = solver_of_edgeuse_or_mate(target, eu, solvers)?
            .ok_or_else(|| ring_without_solver(OP_TOPOLOGY, eu))?;
        geoms.push(solvers.solver(id)?.first_fillet_geom()?);
        solver_ids.push(id);
    }
    for i in 0..n {
        let face = *planes.faces.get(i).ok_or_else(nul)?;
        let p = (i + n - 1) % n;
        let mut fvs = [None; 3];
        for (slot, vtype) in fvs.iter_mut().zip([
            FilletVertexType::Mate,
            FilletVertexType::Precomputed,
            FilletVertexType::Setback,
        ]) {
            let fv = new_corner_vertex(k, pseudo, corner_id)?;
            {
                let v = pseudo.fillet_vertex_mut(fv)?;
                v.set_point_class(PointClassType::Face, Some(EntityRef::Face(face)));
                v.set_fillet_vertex_type(vtype);
            }
            corner.vertices.push(fv);
            *slot = Some(fv);
        }
        let [fv_m, _, fv_s] = fvs;
        for (round, fv) in [(p, fv_m), (i, fv_s)] {
            let id = *solver_ids.get(round).ok_or_else(nul)?;
            let fs = solvers.solver(id)?;
            let g = *geoms.get(round).ok_or_else(nul)?;
            let rail = fs.find_index_of_rail_on_face(target, Some(face))?;
            pseudo.make_rail_edgeuse_on(
                g,
                rail,
                fv,
                OrientType::Unknown,
                None,
                lookup(corner_id, corner),
                fs,
                target,
            )?;
        }
    }

    // the edges: per face, M-B and B-S on it, then the blend after's end section S-M
    let made = || missing_defect(OP_TOPOLOGY, WHY_MADE_VERTICES);
    for i in 0..n {
        let m = *corner.vertices.get(3 * i).ok_or_else(made)?;
        let b = *corner.vertices.get(3 * i + 1).ok_or_else(made)?;
        let s = *corner.vertices.get(3 * i + 2).ok_or_else(made)?;
        let next_m = *corner.vertices.get(3 * ((i + 1) % n)).ok_or_else(made)?;
        for (kk, (from, to)) in [(m, b), (b, s), (s, next_m)].into_iter().enumerate() {
            let e = pseudo.make_fillet_edge(Some(from), Some(to), Some(corner_id))?;
            if kk < 2 {
                let fe = pseudo.fillet_edge_mut(e)?;
                fe.set_fillet_edge_type(FilletEdgeType::Precomputed);
                fe.set_original_face(planes.faces.get(i).copied());
            } else {
                pseudo
                    .fillet_edge_mut(e)?
                    .set_fillet_edge_type(FilletEdgeType::CrossSection);
                let primary = eu1::primary_edgeuse(pseudo.brep(), e)?
                    .ok_or_else(|| missing_defect(OP_TOPOLOGY, WHY_PRIMARY))?;
                pseudo.set_edgeuse_fillet_geom(primary, geoms.get(i).copied())?;
                pseudo.fillet_vertex_mut(s)?.set_mate(0, Some(next_m));
                pseudo.fillet_vertex_mut(next_m)?.set_mate(0, Some(s));
            }
            corner.edges.push(e);
        }
    }

    // each blend ends on its own section; the hole is the corner's
    corner.blending = true;
    corner.bevel = false;
    Ok(Ok(()))
}

/// What the Setback's fill reads of the executive's solvers ([`BallSolvers`]) and, to grow
/// its setbacks beside curved faces (solidcore#2343), the executive's placing of its setback
/// vertices again.
pub trait SetbackSolvers: BallSolvers {
    /// `SmFilletVertex::CalcSetBackVert` of `corner`'s setback vertex `fv`, at the setbacks
    /// `corner` holds ([`SetbackCorner::setbacks`]); its mate gets the matching point.
    ///
    /// # Errors
    /// Those of the executive's `CalcSetBackVert`.
    fn calc_set_back_vert(
        &mut self,
        k: &Kernel,
        target: &Brep,
        pseudo: &mut FilletBrep,
        corner: &FilletCorner,
        fv: VertexId,
    ) -> Result<()>;
}

/// Each blend's surface at its end section, and its rails' direction on it, the rail
/// parameter of its setback vertex and on which side the corner lies.
type Ends = (Vec<Surface>, Vec<(SurfParamType, f64, bool)>);

/// The blends at their end sections as `gather` (the fork's lambda in `BuildSetBackFill`)
/// finds them: each one's surface, and its rails' direction, the rail parameter of its
/// setback vertex and on which side the corner lies.
enum Gathered {
    /// The blends' ends, and each edge's certified rail reach (`BIG_DOUBLE` where no far
    /// corner cuts either rail of that edge's round).
    Ends(Vec<Surface>, Vec<(SurfParamType, f64, bool)>, Vec<f64>),
    /// Refused, with its reason (`pGatherWhy`).
    Refused(&'static str),
    /// A setback vertex not on its rail (`DropPoint` found none): the fork's `SM_ERR`, a
    /// trial not placed while the setbacks grow.
    Unplaced,
    /// A setback that, with its ease, reaches past where a far corner cuts a round's rail.
    PastRails {
        /// The least over the corner's edges of how far along its edge each round's rails
        /// reach from the vertex, less the fit margin: a setback that with its ease is no
        /// longer fits.
        reach: f64,
    },
}

/// The fork's `gather` in `BuildSetBackFill`: each blend at its end section (its surface,
/// its rails' direction on it, the rail parameter of its setback vertex, and on which side
/// the corner lies). Two rules differ from the fork's (solidcore#2835):
/// - the corner lies on the side of the end section that the blend's edge runs on to the
///   vertex (the rail's direction there against the edge's at the setback, in the frame
///   `CalcSetBackVert` places the setback vertex in, `set_back_frame`), where the fork took
///   the end of the rails nearer the vertex;
/// - a setback that with its ease reaches as far along its edge as a far corner cuts one of
///   its round's rails (the rail's far vertex), less the fit margin, is
///   [`Gathered::PastRails`].
#[allow(clippy::too_many_arguments)]
fn gather_ends(
    k: &Kernel,
    target: &Brep,
    pseudo: &FilletBrep,
    corner: &FilletCorner,
    solvers: &dyn BallSolvers,
    faces: &[FaceId],
    tol: f64,
) -> Result<Gathered> {
    let vtx = corner
        .vertex
        .ok_or_else(|| missing_defect(OP_FILL, WHY_CHECKED))?;
    let n = faces.len();
    let mut surfaces: Vec<Surface> = Vec::with_capacity(n);
    let mut sides: Vec<(SurfParamType, f64, bool)> = Vec::with_capacity(n);
    let mut reaches: Vec<f64> = Vec::new();
    let mut reach = BIG_DOUBLE;
    let mut past = false;
    for (i, &face) in faces.iter().enumerate() {
        let s = *corner
            .vertices
            .get(3 * i + 2)
            .ok_or_else(|| missing_defect(OP_FILL, WHY_VERTICES_CHECKED))?;
        if !pseudo.fillet_vertex(s)?.is_processed() {
            return Err(bad_input(
                OP_FILL,
                CornerInput::VertexNotProcessed,
                Some(EntityRef::Vertex(s)),
            ));
        }
        let fv_geoms = pseudo.vertex_fillet_geoms(s)?;
        let [fg] = *fv_geoms.as_slice() else {
            return Err(Failure::new(
                OP_FILL,
                BlendFailure::FilletSetUpInvalid(FilletSetUp::VertexGeoms),
            )
            .with_status(SM_ERR)
            .at(EntityRef::Vertex(s))
            .into_error());
        };
        let solver_id = pseudo.geom(fg)?.solver.ok_or_else(|| {
            solver_input(
                OP_FILL,
                SolverFailure::FilletGeomWithoutSolver { fillet_geom: fg },
                None,
            )
        })?;
        let fs = solvers.solver(solver_id)?;
        // SM_CAST_PTR(SmBSplineSurface, pFG->GetFilletSurface()) (NER): an exact round's
        // cylinder, cone or torus is one, evaluated as its own kind
        let surface = match pseudo.geom(fg)?.fillet_surface(None)? {
            Some(s) if crate::topology::brep::p3::with_nurb(k, s)?.is_some() => s.clone(),
            Some(_) => {
                return Err(unbuildable_missing(
                    OP_FILL,
                    CornerStep::RoundSurfaceNotBSpline,
                ))
            }
            None => {
                return Err(solver_input(
                    OP_FILL,
                    SolverFailure::FilletGeomWithoutSurface { fillet_geom: fg },
                    None,
                ))
            }
        };
        let rail_index = fs.find_index_of_rail_on_face(target, Some(face))?;
        if rail_index > 1 {
            // the face the setback vertex classifies on carries neither rail
            return Err(SolidError::blend(
                OP_FILL,
                BlendFailure::EaseNotBuilt(EaseStop::SetbackFaceCarriesNoRail),
            ));
        }
        let rail = pseudo.geom(fg)?.rail(rail_index).ok_or_else(|| {
            solver_input(
                OP_FILL,
                SolverFailure::FilletGeomWithoutRail {
                    fillet_geom: fg,
                    side: rail_index,
                },
                None,
            )
        })?;
        let rail_curve = edge::curve(pseudo.brep(), rail)?
            .ok_or_else(|| bad_setup(OP_FILL, FilletSetUp::RailCurve, Some(EntityRef::Edge(rail))))?
            .clone();
        let rail_ivl = rail_curve.natural_interval();
        let dropped = rail_curve.drop_point(
            k,
            &rail_ivl,
            pseudo.vertex_point(s)?,
            None,
            tol,
            None,
            SolverOperation::Minimize,
        )?;
        if !dropped.success {
            return Ok(Gathered::Unplaced);
        }
        let end = dropped.parameter;
        let on_rail = rail_curve.evaluate_point(k, end)?;
        // the corner's side of the end section: the side the blend's edge runs on to the
        // vertex. Which end of the rails lies nearer the vertex does not tell it: a round on
        // an arc, extended past a far corner that does not blend, comes back round toward the
        // vertex, nearer it than the end section of a long setback.
        let rail_dir = rail_curve
            .evaluate(k, end, 1, true, false)?
            .get(1)
            .copied()
            .ok_or_else(|| missing_defect(OP_FILL, WHY_DERIVATIVES))?;
        let eu0 = fs.edgeuse(0)?.ok_or_else(|| {
            solver_input(
                OP_FILL,
                SolverFailure::SolverEdgeUseMissing { index: 0 },
                None,
            )
        })?;
        let e = eu1::edge(target, eu0)?.ok_or_else(|| edge_use_without_edge(OP_FILL, eu0))?;
        let setback = corner.set_back_dist_along(target, e)?;
        let (_, edge_dir) = set_back_frame(k, target, e, Some(vtx), setback, OP_FILL)?;
        let from_start = edge::start_vertex(target, e)? == Some(vtx);
        let toward_vertex = if from_start { -edge_dir } else { edge_dir };
        let side = rail_dir.dot(toward_vertex);
        // Only the sign is read. A rail runs along its edge, and the end section is square
        // to the edge, so the product is about the rail's speed; exactly zero (a rail square
        // to its edge) or not finite is no round along the edge.
        if !side.is_finite() || side.abs() <= 0.0 {
            return Err(unbuildable(OP_FILL, CornerStep::RailSquareToEdge));
        }
        // How far along the edge the round's rails reach from the vertex: each rail's far
        // vertex, where a far corner cuts the round, set square onto the edge (the plane
        // `CalcSetBackVert` sets the setback vertex in, there). The bound is open: a setback
        // at it leaves the round no length past its end section. So, as docs/generic-blend.md
        // §3.5 asks, the reach is the cut less the fit margin, a thousand of the edge's
        // tolerances, and the size named there builds (the room `set_backs` gives an edge is
        // closed instead, refused within `tol` of it). Lengths along the edge are measured to
        // a thousandth of `tol` by `along_edge`, and the cut certified to a bracket `tol` wide,
        // as `set_backs` certifies the room.
        let edge_curve =
            edge::evaluation_curve(target, e)?.ok_or_else(|| edge_without_curve(OP_FILL, e))?;
        let edge_ivl = edge::interval(target, e)?;
        let margin = 1000.0 * edge::tolerance(target, e)?;
        let t0 = if from_start {
            edge_ivl.min()
        } else {
            edge_ivl.max()
        };
        let mut edge_reach = BIG_DOUBLE;
        for j in 0..2 {
            let Some(r) = pseudo.geom(fg)?.rail(j) else {
                continue;
            };
            let ends = [
                edge::start_vertex(pseudo.brep(), r)?,
                edge::end_vertex(pseudo.brep(), r)?,
            ];
            for far in ends.into_iter().flatten() {
                // not the corner's own vertices; and a far vertex not yet placed has no
                // point to measure, so a cut there is not seen here
                if corner.vertices.contains(&far) || !pseudo.fillet_vertex(far)?.is_processed() {
                    continue;
                }
                let foot = edge_curve.drop_point(
                    k,
                    &edge_ivl,
                    pseudo.vertex_point(far)?,
                    None,
                    tol,
                    None,
                    SolverOperation::Minimize,
                )?;
                // A vertex with no foot on the edge, or whose foot is the vertex's own end (the
                // drop clamped there: it lies behind the corner, not along the edge), cuts no
                // part of the edge between the corner and its setback: not measured, as one not
                // yet placed. Exact: only a clamped foot is that end.
                if !foot.success || foot.parameter == t0 {
                    continue;
                }
                let t = foot.parameter;
                // certified (#3184): from the cut's lower side, so the size named fits and a
                // setback is built only where it is certified to
                let length = edge_curve.length_bound(
                    k,
                    &Extent1d::from_min_max(smin(t, t0), smax(t, t0)),
                    tol,
                )?;
                let fits = length.lower - margin;
                edge_reach = smin(edge_reach, fits);
                reach = smin(reach, fits);
                if setback + corner.ease_dist > fits + tol {
                    past = true;
                }
            }
        }
        // the rails' direction: the one over the rails' interval whose iso-curve at the end
        // section passes through the rail there
        let dom = surface.natural_uv_domain_with_nurb(k)?;
        let param_tol = 1.0e-9 * (1.0 + rail_ivl.length());
        let mut along = SurfParamType::Unknown;
        for dir in 0..2 {
            if along != SurfParamType::Unknown {
                break;
            }
            let (al, ac) = if dir == 0 {
                (dom.u_interval(), dom.v_interval())
            } else {
                (dom.v_interval(), dom.u_interval())
            };
            if (al.min() - rail_ivl.min()).abs() > param_tol
                || (al.max() - rail_ivl.max()).abs() > param_tol
            {
                continue;
            }
            let uv = |a: f64| {
                if dir == 0 {
                    Point2::new(end, a)
                } else {
                    Point2::new(a, end)
                }
            };
            let pa = surface.evaluate_point(k, uv(ac.min()))?;
            let pb = surface.evaluate_point(k, uv(ac.max()))?;
            if smin(pa.distance(on_rail), pb.distance(on_rail)) <= tol {
                along = if dir == 0 {
                    SurfParamType::U
                } else {
                    SurfParamType::V
                };
            }
        }
        if along == SurfParamType::Unknown {
            return Ok(Gathered::Refused(
                "Fillet Error: a setback corner needs each blend's surface to run along its rails",
            ));
        }
        surfaces.push(surface);
        sides.push((along, end, side > 0.0));
        reaches.push(edge_reach);
    }
    if past {
        return Ok(Gathered::PastRails { reach });
    }
    Ok(Gathered::Ends(surfaces, sides, reaches))
}

/// The fill's rounds from the blends' ends.
fn rounds_of<'s>(surfaces: &'s [Surface], sides: &[(SurfParamType, f64, bool)]) -> Vec<Round<'s>> {
    surfaces
        .iter()
        .zip(sides)
        .map(|(surface, &(along, end, corner_above))| Round {
            surface,
            along,
            end,
            corner_above,
        })
        .collect()
}

/// Use the model's geometric order and section directions for the built rounds.
fn order_round_ends(
    k: &Kernel,
    target: &Brep,
    vertex: VertexId,
    planes: &CornerPlanes,
    setbacks: &[f64],
    ends: Ends,
) -> Result<Ends> {
    let models =
        model_rounds(&planes.planes, &planes.edges, setbacks).map_err(|refusal| refusal.error)?;
    let actual = rounds_of(&ends.0, &ends.1);
    if models.len() != actual.len() {
        return Ok(ends);
    }
    let origin = vertex::point(target, vertex)?;
    let mut surfaces = Vec::new();
    let mut sides = Vec::new();
    for model in &models {
        let Some(real) = actual.get(model.index) else {
            return Ok(ends);
        };
        let Some(reverse) =
            model_end_reversal(k, &model.round(), real, origin).map_err(|refusal| refusal.error)?
        else {
            return Ok(ends);
        };
        let surface = if reverse {
            let mut surface = crate::topology::brep::p3::with_nurb(k, real.surface)?
                .ok_or_else(|| defect(OP_FILL, WHY_CHECKED))?
                .into_owned();
            let across = if real.along == SurfParamType::U {
                SurfParamType::V
            } else {
                SurfParamType::U
            };
            surface.reverse(across)?;
            Surface::from(surface)
        } else {
            real.surface.clone()
        };
        surfaces.push(surface);
        sides.push((real.along, real.end, real.corner_above));
    }
    Ok((surfaces, sides))
}

/// What the growth of a Setback's setbacks beside curved faces works on.
struct Growth<'a> {
    k: &'a Kernel,
    target: &'a Brep,
    planes: &'a CornerPlanes,
    tol: f64,
    ordered_planar_g1: bool,
    /// Use the lift search and its trim check during growth.
    lift_springs: bool,
    /// The planar G1 corner's whose setbacks were grown on the model's rounds
    /// (`certified_scale`) before its fill (equal radii, or one asked,
    /// [`SetbackCorner::model_named`]), so `grow_curved` asks its next thousandth first.
    model_grown: bool,
    /// The setbacks it grows from (the rule's, or the one asked for).
    base: Vec<f64>,
    /// The most each may grow to: for rule setbacks, the lesser of its room less the rule's
    /// quarter radius and its round's certified rail reach less the ease (at least its base);
    /// for an asked setback, the least such reach across the corner's edges (at least the
    /// setback), or `BIG_DOUBLE` where no reach holds it below twice it.
    most: Vec<f64>,
    /// The least rail reach (less ease) that holds a setback below twice it, where one does
    /// (#13647).
    rail_bound: Option<f64>,
}

impl Growth<'_> {
    /// The fork's `place`: the setbacks at `scale` times the base (each held at its most),
    /// the setback vertices placed there (`CalcSetBackVert`), and the blends' ends gathered
    /// there; `None` where a vertex is not placed or the ends are not gathered.
    fn place<S: SetbackSolvers>(
        &self,
        pseudo: &mut FilletBrep,
        corner: &mut FilletCorner,
        solvers: &mut S,
        scale: f64,
    ) -> Result<Option<Ends>> {
        let sb = corner
            .setback
            .as_mut()
            .ok_or_else(|| missing_defect(OP_FILL, WHY_CHECKED))?;
        let mut dist: f64 = 0.0;
        for ((s, &base), &most) in sb.setbacks.iter_mut().zip(&self.base).zip(&self.most) {
            *s = smin(scale * base, most);
            dist = smax(dist, *s);
        }
        corner.set_back_dist = dist;
        for i in 0..self.base.len() {
            let s = *corner
                .vertices
                .get(3 * i + 2)
                .ok_or_else(|| missing_defect(OP_FILL, WHY_VERTICES_CHECKED))?;
            solvers.calc_set_back_vert(self.k, self.target, pseudo, corner, s)?;
            if !pseudo.fillet_vertex(s)?.is_processed() {
                return Ok(None);
            }
        }
        match gather_ends(
            self.k,
            self.target,
            pseudo,
            corner,
            &*solvers,
            &self.planes.faces,
            self.tol,
        )? {
            Gathered::Ends(surfaces, sides, _) if self.ordered_planar_g1 => {
                let vertex = corner
                    .vertex
                    .ok_or_else(|| bad_setup(OP_FILL, FilletSetUp::CornerVertex, None))?;
                let sb = corner
                    .setback
                    .as_ref()
                    .ok_or_else(|| defect(OP_FILL, WHY_CHECKED))?;
                order_round_ends(
                    self.k,
                    self.target,
                    vertex,
                    self.planes,
                    &sb.setbacks,
                    (surfaces, sides),
                )
                .map(Some)
            }
            Gathered::Ends(surfaces, sides, _) => Ok(Some((surfaces, sides))),
            Gathered::Refused(_) | Gathered::Unplaced | Gathered::PastRails { .. } => Ok(None),
        }
    }

    /// The fork's `trial`: whether the fill at `scale` times the base is certified
    /// (`FillHoleProbe`); false where its vertices are not placed or it is refused. Between
    /// planes it stops at the first certified degree (`Probe::certify_only`): the growth
    /// reads only the verdict and fills the hole once at the setbacks it names. A failing
    /// call within it is that call's error.
    fn trial<S: SetbackSolvers>(
        &self,
        pseudo: &mut FilletBrep,
        corner: &mut FilletCorner,
        solvers: &mut S,
        scale: f64,
    ) -> Result<bool> {
        let Some(ends) = self.place(pseudo, corner, solvers, scale)? else {
            return Ok(false);
        };
        let Springs::Clear(fit) = self.cylindrical_springs(pseudo, corner)? else {
            return Ok(false);
        };
        trial_certifies(self.k, &self.planes.planes, self.tol, &ends, &fit.lifts)
    }

    /// Where the lifted springs stand at the setbacks placed; clear where none is lifted.
    fn cylindrical_springs(&self, pseudo: &FilletBrep, corner: &FilletCorner) -> Result<Springs> {
        if !self.lift_springs {
            return Ok(Springs::Clear(FittedSprings::default()));
        }
        springs_on_faces(
            self.k,
            self.target,
            pseudo,
            corner,
            self.planes,
            self.tol,
            true,
        )
    }
}

/// Whether the fill on the blends' ends a growth trial placed (`Growth::place`) is certified
/// (`FillHoleProbe`): between planes it stops at the first certified degree
/// (`Probe::certify_only`). Reads only the kernel, the planes and the ends, so it may run on
/// a worker beside other work ([`build_setback_fill`]). A failing call within it is that
/// call's error.
fn trial_certifies(
    k: &Kernel,
    planes: &[Face],
    tol: f64,
    (surfaces, sides): &Ends,
    lifts: &[f64],
) -> Result<bool> {
    let rounds = rounds_of(surfaces, sides);
    // certified by more than its rounding, so that the setback the growth names builds
    // when asked for (#2243)
    let mut probe = Probe {
        fill: true,
        rounding_margin: true,
        certify_only: true,
        ..Probe::default()
    };
    match fill_hole_probe_with_spring_lifts(
        k,
        planes,
        &rounds,
        tol,
        &mut probe,
        lifts,
        &mut FillStats::default(),
    ) {
        Ok(_) => Ok(true),
        Err(refusal) if refusal.reason.is_some() => Ok(false),
        Err(refusal) => Err(refusal.error),
    }
}

/// The fork's growth in `BuildSetBackFill` (37c9e1d; #85 C, the owner's section 28): beside
/// a curved face, the rule's setbacks, or the one asked for, grow to the least scale at which
/// the fill is certified, with the real rounds: each trial moves the setback vertices
/// ([`SetbackSolvers::calc_set_back_vert`] at the scaled setbacks, each held at its `most`:
/// its room less a quarter radius, and its rails' certified reach less the ease where a far
/// corner cuts them, #13647) and fills the hole from the least degree up. Where the model's
/// rounds grew them already (`Growth::model_grown`), their next thousandth first, the answer
/// where it certifies. Else twice them, or the last scale before the placement or spring
/// checks stop growth on a cylinder with unequal rounds. Then the planar search's bisection on
/// the grid of thousandths (`certified_scale`, the fork's 20b1c01, where 37c9e1d bisected to
/// `1e-2`): the smallest certifying scale whose neighbour below fails, in at most 11 trials
/// (12 where the next thousandth was asked first). A trial is certified only by more than its
/// certificate's rounding bound (`Probe::rounding_margin`, #2243), so that the corner built
/// afresh there, as the caller builds it or a caller asking that setback would, is certified
/// too. None up to twice them: refused as [`BlendRefusal::SetbackUncertified`], naming none;
/// where the rails' reach (`Growth::rail_bound`) held the growth, refused as
/// [`BlendRefusal::SetbackUncertifiedWithinRails`] naming that reach. One asked for that
/// certifies only grown: refused, naming the setback that builds, held at its `most` (or
/// none, where that one does not fit with its ease). Returns the blends' ends where the
/// setbacks found put them.
fn grow_curved<S: SetbackSolvers>(
    growth: &Growth<'_>,
    pseudo: &mut FilletBrep,
    corner: &mut FilletCorner,
    solvers: &mut S,
    asked: Option<SetBackFill>,
    curved: bool,
    hi_scale: f64,
    next_done: Option<Result<bool>>,
) -> Result<core::result::Result<(Ends, FittedSprings), SetbackRefusal>> {
    // The equal-radius planar G1 corner's setbacks were grown on the model's rounds
    // (`certified_scale`) before its fill: the fill on its real rounds is asked first at the
    // grid's next thousandth (1, the setbacks themselves, was refused). Certified there, that
    // is the search's answer (the smallest certifying scale whose neighbour below fails), in
    // one trial instead of eleven (the r5 box corner's grew 2.6 s to 5.9409, at 1.001).
    // `next_done`: that trial, run already beside the fill at the setbacks themselves
    // ([`build_setback_fill`]), on the same state: its verdict, or its error, taken here.
    let next = growth.model_grown
        && match next_done {
            Some(done) => done?,
            None => growth.trial(pseudo, corner, solvers, 1.001)?,
        };
    let top = (hi_scale * 1000.0) as i32;
    let mut clear_top = top;
    let mut trim_limit = None;
    if growth.lift_springs {
        // Bracket the scales with both placed ends and proved springs before
        // testing curvature. Each rejection replaces the upper end of the
        // bracket. Only a spring failure after placement sets a trim limit, the
        // one just above the scales left.
        let mut blocked = |step| -> Result<bool> {
            let scale = f64::from(step) / 1000.0;
            trim_limit = match growth.place(pseudo, corner, solvers, scale)? {
                None => None,
                Some(_) => match growth.cylindrical_springs(pseudo, corner)? {
                    Springs::Clear(_) => return Ok(false),
                    Springs::Leave => Some(SetbackUncertifiedWhy::SpringLeaves),
                    Springs::Holds => Some(SetbackUncertifiedWhy::PieceHoldsEdge),
                    // no spring, so no fill is made there
                    Springs::Unmade => Some(SetbackUncertifiedWhy::ConcaveFill),
                },
            };
            Ok(true)
        };
        if blocked(top)? {
            clear_top = bisect_thousandths(1000, top, &mut blocked)? - 1;
        }
    }
    let trial_scale = if clear_top == top {
        2.0
    } else {
        f64::from(clear_top) / 1000.0
    };
    if !next && (clear_top <= 1000 || !growth.trial(pseudo, corner, solvers, trial_scale)?) {
        if let Some(why_kind) = trim_limit {
            let why = if why_kind == SetbackUncertifiedWhy::PieceHoldsEdge {
                "Fillet Error: no setback fill is certified below where the corner's piece of a face is not shown to hold no other edge or loop of it"
            } else {
                "Fillet Error: no setback fill is certified within the spring curve's trim limit"
            };
            return Ok(Err(SetbackRefusal::none_certified(
                why,
                corner.vertex,
                why_kind,
            )));
        }
        if let Some(reach) = growth.rail_bound {
            let why = if let Some(a) = asked {
                format!(
                    "Fillet Error: no setback from {} up to {} (where a far corner cuts a round) keeps the setback corner's fill no more concave than its faces",
                    fmt_g(a.setback),
                    fmt_g(reach)
                )
            } else {
                let tried: Vec<String> = growth
                    .base
                    .iter()
                    .zip(&growth.most)
                    .map(|(&b, &m)| fmt_g(smin(2.0 * b, m)))
                    .collect();
                format!(
                    "Fillet Error: no setbacks within the rounds' rail reach of {} (where a far corner cuts a round; tried up to: {}) keep the setback corner's fill no more concave than its faces",
                    fmt_g(reach),
                    tried.join(", ")
                )
            };
            let refusal = SetbackRefusal::no_room(why, Some(0.0));
            return Ok(Err(match corner.vertex {
                Some(vertex) => {
                    refusal.typed(BlendRefusal::SetbackUncertifiedWithinRails { vertex, reach })
                }
                None => refusal,
            }));
        }
        let why = if let Some(a) = asked {
            format!(
                "Fillet Error: no setback up to twice {} keeps the setback corner's fill no more concave than its faces",
                fmt_g(a.setback)
            )
        } else {
            "Fillet Error: no setbacks within the corner's edges keep its fill no more concave than its faces".to_owned()
        };
        let why_kind = if curved {
            SetbackUncertifiedWhy::ConcaveFill
        } else {
            SetbackUncertifiedWhy::ConvexFill
        };
        return Ok(Err(SetbackRefusal::none_certified(
            why,
            corner.vertex,
            why_kind,
        )));
    }
    // The planar search's (`certified_scale`, #2382, the fork's 20b1c01): the smallest
    // certifying scale on the grid of thousandths whose neighbour below fails, by bisection
    // from 1 (the fill at the setbacks themselves, refused) and 2. Each trial holds every
    // setback at its `most`, so a scale past the rails' reach tries the fill at that reach.
    let hi = if next {
        1001
    } else {
        bisect_thousandths(1000, clear_top, |i| {
            growth.trial(pseudo, corner, solvers, f64::from(i) / 1000.0)
        })?
    };
    let hi = f64::from(hi) / 1000.0;
    let Some(ends) = growth.place(pseudo, corner, solvers, hi)? else {
        return Err(unbuildable(OP_FILL, CornerStep::SetbackGrowthUnplaced));
    };
    // the setbacks the fill needs keep every spring curve on its face, or none is taken
    // (#2343 (d)): the growth finds no smaller one certified, and a spring curve off its face
    // at these is taken to stay off it at every larger one (as the growth takes
    // certification, checked on the cases, not proved)
    let springs = if curved {
        springs_on_faces(
            growth.k,
            growth.target,
            pseudo,
            corner,
            growth.planes,
            growth.tol,
            growth.lift_springs,
        )?
    } else {
        Springs::Clear(FittedSprings::default())
    };
    if matches!(springs, Springs::Leave | Springs::Holds) {
        let (what, why_kind) = if matches!(springs, Springs::Leave) {
            (
                "a spring curve is not shown to stay on its face",
                SetbackUncertifiedWhy::SpringLeaves,
            )
        } else {
            (
                "the corner's piece of a face is not shown to hold no other edge or loop of it",
                SetbackUncertifiedWhy::PieceHoldsEdge,
            )
        };
        return Ok(Err(SetbackRefusal::none_certified(
            format!(
                "Fillet Error: the setback corner's fill stays no more concave than its faces only from {} times its setbacks, where {what}: no setback builds",
                fmt_g(hi)
            ),
            corner.vertex,
            why_kind,
        )));
    }
    if let Some(a) = asked {
        let room = &corner
            .setback
            .as_ref()
            .ok_or_else(|| defect(OP_FILL, WHY_CHECKED))?
            .room;
        // the setback the trial at `hi` placed: held at its `most`, the rails' reach (#13647);
        // grown from the one asked, or from the model's grown one (`SetbackCorner::model_named`)
        let from = growth.base.iter().copied().fold(0.0, smax);
        let grown = growth.most.iter().fold(hi * from, |g, &m| smin(g, m));
        let fits_room = room.iter().all(|&r| grown + a.ease < r);
        let builds = if fits_room { grown } else { 0.0 };
        // between planes the certificate is the G1 fill's convexity (graph_g1); beside a
        // curved face, no more concave than its faces (ruling (a))
        let (stay, why_kind) = if curved {
            (
                "stay no more concave than its faces",
                SetbackTooShortWhy::ConcaveFill,
            )
        } else {
            ("stay convex", SetbackTooShortWhy::ConvexFill)
        };
        let why = if fits_room {
            format!(
                "Fillet Error: a setback of {} is too short for the setback corner's fill to {stay}: a setback of {} builds it",
                fmt_g(a.setback),
                fmt_g(builds)
            )
        } else {
            format!(
                "Fillet Error: a setback of {} is too short for the setback corner's fill to {stay}, and the {} that would be does not fit on its edges",
                fmt_g(a.setback),
                fmt_g(grown)
            )
        };
        // the least setback that builds, or, where that one does not fit, none
        if !fits_room {
            return Ok(Err(SetbackRefusal::none_certified(
                why,
                corner.vertex,
                SetbackUncertifiedWhy::PastRoom,
            )));
        }
        let refusal = SetbackRefusal::no_room(why, Some(builds));
        return Ok(Err(match corner.vertex {
            Some(vertex) => refusal.typed(BlendRefusal::SetbackTooShort {
                vertex,
                least: builds,
                why: why_kind,
            }),
            None => refusal,
        }));
    }
    let fit = match springs {
        Springs::Clear(fit) => fit,
        _ => FittedSprings::default(),
    };
    Ok(Ok((ends, fit)))
}

/// Where a Setback's spring curves stand on its faces ([`springs_on_faces`]).
enum Springs {
    /// Each proved to keep clear of every other edge of its face.
    Clear(FittedSprings),
    /// One comes within its gap of another edge of its face, or is not shown not to.
    Leave,
    /// One is not made: [`spring_curve`] refuses the rails' ends (the fill, which makes it
    /// from the same ends, says why).
    Unmade,
    /// Each keeps clear, but the corner's piece of a face holds another edge or loop of the
    /// face, or is not shown not to (solidcore#2343 (d), condition 2).
    Holds,
}

#[derive(Default)]
struct FittedSprings {
    curves: Vec<SpringCurve>,
    /// One entry per face when the lift search certified the springs, including zero lifts.
    lifts: Vec<f64>,
}

/// The derivative along `v` of `face`'s unit normal field ([`Face::distance`]'s normal, out
/// of the material, at any point) at `x`: zero on a plane; a sphere's `side (v - (v . u) u) /
/// |x - c|` (u the unit direction from its centre); a cylinder's or cone's `side cos v_t /
/// rho`, `v_t` the part of `v` along the circle about the axis through `x`, rho that circle's
/// radius and `cos` that of the cone's half angle (1 on a cylinder). `None` on a quadric's
/// centre or axis.
fn normal_turn(face: &Face, x: Point3, v: Vec3) -> Option<Vec3> {
    let u = x - face.point;
    match face.kind {
        FaceKind::Plane => Some(Vec3::ZERO),
        FaceKind::Sphere => {
            let len = u.length();
            let d = u.unitize().ok()?;
            Some((v - d * v.dot(d)) * (face.side / len))
        }
        FaceKind::Cylinder | FaceKind::Cone => {
            let r = u - face.axis * u.dot(face.axis);
            let rho = r.length();
            let d = r.unitize().ok()?;
            let along = v - d * v.dot(d) - face.axis * v.dot(face.axis);
            let cos = 1.0 / sqrt(1.0 + face.slope * face.slope);
            Some(along * (face.side * cos / rho))
        }
    }
}

/// The unit direction (either way) of the rail on `face` of the round of radius `r`, at its
/// end `p` on `face` whose other end is `q` on `other` (the round's two contact points in one
/// section; `sign` `+1` at a convex corner, `-1` at a concave one). In closed form, not from
/// the rail as traced, which runs only from the setback the corner was made at outward: the
/// ball's centre is `c = p - sign r n(p)` and runs along `n(p) x m(q)` (n, m the faces'
/// normals, constant along their normal lines), the rail is `c + sign r n(c)`, so its
/// direction is that of the centre's plus `sign r` times the normal's turn along it
/// ([`normal_turn`]). Where the centre runs along a principal direction of `face` (a round
/// along a line or circle of a cylinder, any round on a sphere) the turn only scales it.
/// `None` where the faces' normals are parallel there, or a normal's turn is not defined.
fn rail_direction(
    face: &Face,
    p: Point3,
    other: &Face,
    q: Point3,
    r: f64,
    sign: f64,
) -> Option<Vec3> {
    let (_, n) = face.distance(p);
    let (_, m) = other.distance(q);
    let centre = p - n * (sign * r);
    let along = n.cross(m);
    let turn = normal_turn(face, centre, along)?;
    (along + turn * (sign * r)).unitize().ok()
}

/// [`rail_direction`] at the round along `edge_id`, turned toward the corner's vertex: the
/// side the edge runs on to the vertex at its setback (as `gather_ends` takes the corner's
/// side of an end section). `None` where the direction is not found, or it runs square to
/// the edge there.
#[allow(clippy::too_many_arguments)]
fn rail_toward_vertex(
    k: &Kernel,
    target: &Brep,
    corner: &FilletCorner,
    edge_id: EdgeId,
    face: &Face,
    p: Point3,
    other: &Face,
    q: Point3,
    r: f64,
    sign: f64,
) -> Result<Option<Vec3>> {
    let vtx = corner
        .vertex
        .ok_or_else(|| missing_defect(OP_FILL, WHY_CHECKED))?;
    let Some(t) = rail_direction(face, p, other, q, r, sign) else {
        return Ok(None);
    };
    let setback = corner.set_back_dist_along(target, edge_id)?;
    let (_, edge_dir) = set_back_frame(k, target, edge_id, Some(vtx), setback, OP_FILL)?;
    let from_start = edge::start_vertex(target, edge_id)? == Some(vtx);
    let side = t.dot(if from_start { -edge_dir } else { edge_dir });
    if !side.is_finite() || side.abs() <= 0.0 {
        return Ok(None);
    }
    Ok(Some(if side > 0.0 { t } else { -t }))
}

/// The corner's spring curves, one per face, at the setbacks its vertices are placed at, as
/// the fill makes them ([`spring_curve`]): on face `F_i`, from `S_i`, the end of the blend
/// after `F_i`, leaving its rail toward the vertex, to `M_i`, the end of the blend before,
/// tangent to both rails ([`rail_toward_vertex`], each with the blend's other end, on its
/// other face, the mate of its end on `F_i`). [`Springs::Leave`] where a rail's direction is
/// not found (not shown to stay on its face); [`Springs::Unmade`] where [`spring_curve`]
/// refuses the rails' ends.
fn corner_springs(
    k: &Kernel,
    target: &Brep,
    pseudo: &FilletBrep,
    corner: &FilletCorner,
    planes: &CornerPlanes,
) -> Result<core::result::Result<Vec<SpringCurve>, Springs>> {
    let nul = || missing_defect(OP_FILL, WHY_PER_EDGE);
    let checked = || missing_defect(OP_FILL, WHY_CHECKED);
    let all = corner.all_eus.as_ref().ok_or_else(checked)?;
    let sign = if corner.setback.as_ref().ok_or_else(checked)?.convex {
        1.0
    } else {
        -1.0
    };
    // one plane per face, as `corner_planes` and `corner_quadrics` make them
    let n = planes.planes.len();
    let point = |i: usize| -> Result<Point3> {
        pseudo.vertex_point(
            *corner
                .vertices
                .get(i)
                .ok_or_else(|| missing_defect(OP_FILL, WHY_VERTICES_CHECKED))?,
        )
    };
    let mut springs = Vec::new();
    // (`n` is at least one inside the loop over the planes)
    for (f, plane) in planes.planes.iter().enumerate() {
        let before = (f + n - 1) % n;
        let after = (f + 1) % n;
        let mut ends = [(Point3::ZERO, None); 2];
        // S_f with its mate M_(f+1) on F_(f+1); M_f with its mate S_(f-1) on F_(f-1)
        for (slot, (blend, at, mate, other)) in ends.iter_mut().zip([
            (f, 3 * f + 2, 3 * after, after),
            (before, 3 * f, 3 * before + 2, before),
        ]) {
            let eu = *all.get(blend).ok_or_else(nul)?;
            let e = eu1::edge(target, eu)?.ok_or_else(|| edge_use_without_edge(OP_FILL, eu))?;
            let p = point(at)?;
            let tangent = rail_toward_vertex(
                k,
                target,
                corner,
                e,
                plane,
                p,
                planes.planes.get(other).ok_or_else(nul)?,
                point(mate)?,
                planes.edges.get(blend).ok_or_else(nul)?.radius,
                sign,
            )?;
            *slot = (p, tangent);
        }
        let [(p, Some(tp)), (q, Some(tq))] = ends else {
            return Ok(Err(Springs::Leave));
        };
        let Ok(spring) = spring_curve(plane, p, tp, q, -tq) else {
            return Ok(Err(Springs::Unmade));
        };
        springs.push(spring);
    }
    Ok(Ok(springs))
}

/// solidcore#2343 (d), the owner's ruling B there: whether the corner's spring curves
/// ([`corner_springs`]) stay inside their trimmed faces. Each starts inside its face and
/// keeps clear of the trim edges by both tolerances. The rail construction supplies clearance
/// at the two blended edges at the vertex for unshifted springs. Check those edges too when
/// the cylinder's spring can move axially. A trim without a Bézier enclosure has no clearance
/// certificate.
fn springs_on_faces(
    k: &Kernel,
    target: &Brep,
    pseudo: &FilletBrep,
    corner: &FilletCorner,
    planes: &CornerPlanes,
    tol: f64,
    lift_cylindrical: bool,
) -> Result<Springs> {
    let vtx = corner
        .vertex
        .ok_or_else(|| missing_defect(OP_FILL, WHY_CHECKED))?;
    let mut springs = match corner_springs(k, target, pseudo, corner, planes)? {
        Ok(springs) => springs,
        Err(verdict) => return Ok(verdict),
    };
    let mut lifts = Vec::new();
    for (f, ((&face, plane), spring)) in planes
        .faces
        .iter()
        .zip(&planes.planes)
        .zip(&mut springs)
        .enumerate()
    {
        let use_chord = lift_cylindrical && uses_cylindrical_chord(planes, f);
        let Some(trims) = spring_trims(k, target, face, vtx, tol, use_chord)? else {
            return Ok(Springs::Leave);
        };
        if use_chord {
            // Clearance must spend at least one pair per piece, whatever the lift.
            if trims
                .iter()
                .any(|(pieces, _)| pieces.len() > on_face::PAIRS)
            {
                return Ok(Springs::Leave);
            }
            let bounds = || crate::query::face::p1::proved_bounding_box(k, target, face, &mut None);
            let mut holds = false;
            let clear_piece = |trial: &SpringCurve, extra: f64| -> Result<bool> {
                let halves = spring_halves(trial);
                if !spring_clear(k, halves, &trims, extra)? {
                    return Ok(false);
                }
                let fitted = std::iter::once((f, halves));
                let fits =
                    pieces_hold(k, target, pseudo, corner, planes, fitted, tol)? == Decision::Clear;
                holds |= !fits;
                Ok(fits)
            };
            let Some((fitted, lift)) =
                on_face::fit_cylindrical_spring(k, spring, plane.axis, bounds, clear_piece)?
            else {
                return Ok(if holds {
                    Springs::Holds
                } else {
                    Springs::Leave
                });
            };
            *spring = fitted;
            lifts.push(lift);
        } else {
            if !spring_clear(k, spring_halves(spring), &trims, 0.0)? {
                return Ok(Springs::Leave);
            }
            if lift_cylindrical {
                lifts.push(0.0);
            }
        }
    }
    // The cylindrical coefficient search already checked its own removed pieces.
    let remaining = springs
        .iter()
        .enumerate()
        .filter(|&(f, _)| !lift_cylindrical || !uses_cylindrical_chord(planes, f))
        .map(|(f, spring)| (f, spring_halves(spring)));
    Ok(
        match pieces_hold(k, target, pseudo, corner, planes, remaining, tol)? {
            Decision::Clear => Springs::Clear(FittedSprings {
                curves: springs,
                lifts,
            }),
            Decision::Blocked | Decision::Undecided => Springs::Holds,
        },
    )
}

/// Try the lifted spring before falling back to the unshifted spring and its trim check.
fn springs_at_setback(
    k: &Kernel,
    target: &Brep,
    pseudo: &FilletBrep,
    corner: &FilletCorner,
    planes: &CornerPlanes,
    tol: f64,
) -> Result<Springs> {
    let lift = (0..planes.planes.len()).any(|f| uses_cylindrical_chord(planes, f));
    let springs = springs_on_faces(k, target, pseudo, corner, planes, tol, lift)?;
    if lift && matches!(springs, Springs::Leave | Springs::Holds) {
        if let Springs::Clear(fit) =
            springs_on_faces(k, target, pseudo, corner, planes, tol, false)?
        {
            return Ok(Springs::Clear(fit));
        }
    }
    Ok(springs)
}

type TrimPieces = Vec<(Vec<Vec<on_face::Hom>>, f64)>;

fn spring_trims(
    k: &Kernel,
    target: &Brep,
    face: FaceId,
    vertex: VertexId,
    tol: f64,
    include_incident: bool,
) -> Result<Option<TrimPieces>> {
    let mut trims = Vec::new();
    let mut seen = Vec::new();
    k.check_cancelled(OP_FILL)?;
    for e in face4::edges(target, face, None, false, None)? {
        k.check_cancelled(OP_FILL)?;
        if seen.contains(&e) {
            continue;
        }
        seen.push(e);
        if !include_incident
            && (edge::start_vertex(target, e)? == Some(vertex)
                || edge::end_vertex(target, e)? == Some(vertex))
        {
            continue;
        }
        let Some(curve) = edge::curve(target, e)? else {
            return Ok(None);
        };
        let Some(spans) = on_face::bezier_spans(k, curve)? else {
            return Ok(None);
        };
        let gap = tol + edge::tolerance(target, e)?;
        let (pieces, off) = if include_incident {
            let ivl = edge::interval(target, e)?;
            let ends = [
                curve.evaluate_point(k, ivl.min())?,
                curve.evaluate_point(k, ivl.max())?,
            ];
            edge_pieces(&spans, ivl.min(), ivl.max(), &ends, gap)
        } else {
            (spans.into_iter().map(|(_, p)| p).collect(), 0.0)
        };
        trims.push((pieces, gap + off));
    }
    Ok(Some(trims))
}

fn spring_halves(spring: &SpringCurve) -> [&[on_face::Hom]; 2] {
    [&spring.from_p.curve, &spring.from_q.curve]
}

fn spring_clear(
    k: &Kernel,
    halves: [&[on_face::Hom]; 2],
    trims: &TrimPieces,
    extra: f64,
) -> Result<bool> {
    for (pieces, gap) in trims {
        for half in halves {
            if on_face::clear_of(k, half, pieces, *gap + extra)? != Clearance::Clear {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

fn uses_cylindrical_chord(planes: &CornerPlanes, face: usize) -> bool {
    let before = if face == 0 {
        planes.edges.last()
    } else {
        planes.edges.get(face - 1)
    };
    planes
        .planes
        .get(face)
        .is_some_and(|f| f.kind == FaceKind::Cylinder)
        && planes
            .edges
            .get(face)
            .zip(before)
            .is_some_and(|(a, b)| a.radius.to_bits() != b.radius.to_bits())
}

/// [`edge_to_setback`]'s answer: the restricted pieces with their rounding, the setback point
/// and the edge's tangent there.
type EdgeRun = (Vec<(Vec<on_face::Hom>, f64)>, Point3, Vec3);

/// Blended edge `e`'s curve from the corner's vertex `vtx` to its setback point, as the rational
/// Bezier pieces of its B-spline restricted there ([`restrict`]), each with its rounding, and
/// the setback point and the edge's tangent there ([`set_back_frame`]'s, which the end section
/// is square to). `None` where the curve has no hull ([`on_face::bezier_spans`]) or its
/// pieces do not run from the vertex to the setback point within the edge's tolerance and
/// `tol` (a curve whose parameter is not its B-spline's).
fn edge_to_setback(
    k: &Kernel,
    target: &Brep,
    corner: &FilletCorner,
    vtx: VertexId,
    e: EdgeId,
    tol: f64,
) -> Result<Option<EdgeRun>> {
    let setback = corner.set_back_dist_along(target, e)?;
    let (curve, from, to) = set_back_params(k, target, e, Some(vtx), setback, OP_FILL)?;
    let (at, along) = set_back_frame(k, target, e, Some(vtx), setback, OP_FILL)?;
    let Some(spans) = on_face::bezier_spans(k, curve)? else {
        return Ok(None);
    };
    let parts = restrict(&spans, from, to);
    let near = tol + edge::tolerance(target, e)?;
    let euclid = |h: &on_face::Hom| Point3::new(h[0] / h[3], h[1] / h[3], h[2] / h[3]);
    let (Some(first), Some(last)) = (
        parts.first().and_then(|(p, _)| p.first()),
        parts.last().and_then(|(p, _)| p.last()),
    ) else {
        return Ok(None);
    };
    let vpoint = vertex::point(target, vtx)?;
    let from_vertex = euclid(first).distance(vpoint) <= near && euclid(last).distance(at) <= near;
    if !from_vertex {
        return Ok(None);
    }
    Ok(Some((parts, at, along)))
}

/// The rational Bezier pieces of an edge's curve over its own interval `[lo, hi]`
/// ([`restrict`]) and their largest rounding past [`on_face::clear_of`]'s count, where they
/// run from the edge's first point to its last of `points` within `near` (the curve's
/// parameter its B-spline's); otherwise the whole curve's pieces, which hold the edge.
fn edge_pieces(
    spans: &[on_face::Span],
    lo: f64,
    hi: f64,
    points: &[Point3],
    near: f64,
) -> (Vec<Vec<on_face::Hom>>, f64) {
    let euclid = |h: &on_face::Hom| Point3::new(h[0] / h[3], h[1] / h[3], h[2] / h[3]);
    let parts = restrict(spans, lo, hi);
    let ends = (
        parts.first().and_then(|(p, _)| p.first()).map(euclid),
        parts.last().and_then(|(p, _)| p.last()).map(euclid),
    );
    if let ((Some(a), Some(b)), Some(&pa), Some(&pb)) = (ends, points.first(), points.last()) {
        if a.distance(pa) <= near && b.distance(pb) <= near {
            let off = parts.iter().fold(0.0f64, |m, (_, o)| m.max(*o));
            return (parts.into_iter().map(|(p, _)| p).collect(), off);
        }
    }
    (spans.iter().map(|(_, p)| p.clone()).collect(), 0.0)
}

/// solidcore#2343 (d), condition 2: whether the corner's piece of each face
/// ([`CornerPiece`]) holds another edge or loop of the face, at the setbacks its vertices are
/// placed at, its spring curves `springs` ([`corner_springs`]). On face `F_f` the piece runs
/// from the vertex along the blended edge after `F_f` to its setback point, along that
/// blend's end section on the face to its rail end `S_f` ([`section_trace`]), along the
/// spring curve to `M_f`, along the end section of the blend before `F_f` to its setback
/// point, and back along that blend's edge to the vertex; each other edge of the face (not at
/// the vertex, its seam edges once) is decided against it ([`CornerPiece::decide`]), with the
/// gap the spring curves keep ([`springs_on_faces`]). [`Decision::Undecided`] where a side is
/// not made or the plane does not map it.
#[allow(clippy::too_many_arguments)]
fn pieces_hold<'a>(
    k: &Kernel,
    target: &Brep,
    pseudo: &FilletBrep,
    corner: &FilletCorner,
    planes: &CornerPlanes,
    springs: impl IntoIterator<Item = (usize, [&'a [on_face::Hom]; 2])>,
    tol: f64,
) -> Result<Decision> {
    let nul = || missing_defect(OP_FILL, WHY_PER_EDGE);
    let checked = || missing_defect(OP_FILL, WHY_CHECKED);
    let vtx = corner.vertex.ok_or_else(checked)?;
    let all = corner.all_eus.as_ref().ok_or_else(checked)?;
    let n = planes.faces.len();
    let point = |i: usize| -> Result<Point3> {
        pseudo.vertex_point(
            *corner
                .vertices
                .get(i)
                .ok_or_else(|| missing_defect(OP_FILL, WHY_VERTICES_CHECKED))?,
        )
    };
    for (f, [from_p, from_q]) in springs {
        k.check_cancelled(OP_FILL)?;
        let (Some(&face_id), Some(face)) = (planes.faces.get(f), planes.planes.get(f)) else {
            return Ok(Decision::Undecided);
        };
        let before = (f + n - 1) % n;
        let (s_f, m_f) = (point(3 * f + 2)?, point(3 * f)?);
        let Ok(plane) = FacePlane::new(face, s_f, m_f) else {
            return Ok(Decision::Undecided);
        };
        let ring_edge = |at: usize| -> Result<EdgeId> {
            let eu = *all.get(at).ok_or_else(nul)?;
            eu1::edge(target, eu)?.ok_or_else(|| edge_use_without_edge(OP_FILL, eu))
        };
        let (after_edge, before_edge) = (ring_edge(f)?, ring_edge(before)?);
        let (Some((after, e_after, along_after)), Some((before_parts, e_before, along_before))) = (
            edge_to_setback(k, target, corner, vtx, after_edge, tol)?,
            edge_to_setback(k, target, corner, vtx, before_edge, tol)?,
        ) else {
            return Ok(Decision::Undecided);
        };
        let (Some(section_after), Some(section_before)) = (
            section_trace(face, along_after, e_after, s_f, tol),
            section_trace(face, along_before, e_before, m_f, tol),
        ) else {
            return Ok(Decision::Undecided);
        };
        let mut piece = CornerPiece::new(plane);
        let mut made = true;
        for (part, off) in after {
            made &= piece.push(part, off, false);
        }
        made &= piece.push(section_after.0, section_after.1, false);
        made &= piece.push(from_p.to_vec(), 0.0, true);
        let mut from_q = from_q.to_vec();
        from_q.reverse();
        made &= piece.push(from_q, 0.0, true);
        let (mut back, off) = section_before;
        back.reverse();
        made &= piece.push(back, off, false);
        for (mut part, off) in before_parts.into_iter().rev() {
            part.reverse();
            made &= piece.push(part, off, false);
        }
        if !made {
            return Ok(Decision::Undecided);
        }
        let mut others = Vec::new();
        let mut seen = Vec::new();
        k.check_cancelled(OP_FILL)?;
        for e in face4::edges(target, face_id, None, false, None)? {
            k.check_cancelled(OP_FILL)?;
            if seen.contains(&e) {
                continue;
            }
            seen.push(e);
            // an edge at the vertex is left out, as condition 1 leaves it out: at a Setback
            // corner the face meets the vertex between its two blended edges only, which
            // bound the piece themselves (the piece's sides along them stop at their
            // setbacks, and (a) checks the rest of the face's edges against those sides). A
            // seam ending at the vertex, or a third edge of the face's loop there, is not
            // expected at a Setback corner and is not checked.
            if edge::start_vertex(target, e)? == Some(vtx)
                || edge::end_vertex(target, e)? == Some(vtx)
            {
                continue;
            }
            let Some(curve) = edge::curve(target, e)? else {
                return Ok(Decision::Undecided);
            };
            let Some(spans) = on_face::bezier_spans(k, curve)? else {
                return Ok(Decision::Undecided);
            };
            let ivl = edge::interval(target, e)?;
            let mut points = Vec::new();
            for t in [ivl.min(), ivl.mid(), ivl.max()] {
                points.push(curve.evaluate_point(k, t)?);
            }
            let edge_tol = edge::tolerance(target, e)?;
            let (pieces, off) = edge_pieces(&spans, ivl.min(), ivl.max(), &points, tol + edge_tol);
            others.push(OtherEdge {
                pieces,
                gap: tol + edge_tol + off,
                points,
            });
        }
        match piece.decide(k, &others)? {
            Decision::Clear => {}
            other => return Ok(other),
        }
    }
    Ok(Decision::Clear)
}

/// How many times [`springs_refusal`] halves the last cell of its grid of thousandths at
/// most: a thousandth of a setback of a metre is halved below 1e-9 in 30.
const REFINE: usize = 30;

/// What a setback that takes a spring curve off its face does, for [`setback_too_long`].
const SPRING_LEAVES: &str =
    "takes a setback corner's spring curve off its face (it comes within the tolerances of another edge of the face, or is not shown not to)";

/// What a setback whose corner's piece of a face holds another edge does, for
/// [`setback_too_long`].
const PIECE_HOLDS: &str =
    "takes a piece out of a face at the setback corner that holds another edge or loop of the face (or is not shown not to)";

/// The largest scale of a setback corner's setbacks (`growth`'s base) at which `off` finds
/// nothing wrong, to the corner's tolerance: the growth's bisection on the grid of thousandths
/// ([`bisect_thousandths`]) brackets it between 1 and `least_scale`, the least at which every
/// setback reaches its edge's least, where the rails cross; the last grid cell is then halved
/// until it is shorter than the tolerance along every edge ([`REFINE`] halvings at most). The
/// search assumes that what `off` checks, clear at a scale, stays clear at every smaller one:
/// checked on the cases, not proved. The scale named is always one `off` itself found clear
/// (the bisection's `hi - 1` is an index it was asked about and cleared, or the grid's first;
/// each halving keeps its cleared end), so it is sound even where that assumption fails: it
/// can only be smaller than need be. `None` where none at or above `least_scale` is clear.
fn largest_clear_scale(
    growth: &Growth<'_>,
    least_scale: f64,
    mut off: impl FnMut(f64) -> Result<bool>,
) -> Result<Option<f64>> {
    let longest = growth.base.iter().fold(0.0f64, |m, &s| smax(m, s));
    let lo = (1..1000).find(|&i| f64::from(i) >= 1000.0 * least_scale);
    Ok(match lo {
        Some(lo) if !off(f64::from(lo) / 1000.0)? => {
            // hi - 1: lo, or an index the bisection asked about and found clear
            let hi = bisect_thousandths(lo, 1000, |i| off(f64::from(i) / 1000.0))?;
            let (mut clear, mut out) = (f64::from(hi - 1) / 1000.0, f64::from(hi) / 1000.0);
            for _ in 0..REFINE {
                if (out - clear) * longest <= growth.tol {
                    break;
                }
                let mid = 0.5 * (clear + out);
                if off(mid)? {
                    out = mid;
                } else {
                    clear = mid;
                }
            }
            Some(clear)
        }
        _ => None,
    })
}

/// solidcore#2343 (d): where a spring curve leaves its face at the corner's setbacks, or the
/// corner's piece of a face holds another edge of it ([`springs_on_faces`]: conditions 1 and
/// 2), the refusal naming the largest common scale of them at which neither happens, to the
/// corner's tolerance ([`largest_clear_scale`], each trial placing the setback vertices again
/// as the growth does). One asked for is refused as [`BlendRefusal::SetbackTooLong`] naming
/// that scale times it, [`SetbackTooLongWhy::SpringLeaves`] or
/// [`SetbackTooLongWhy::PieceHoldsEdge`] by which condition the asked setbacks fail; the
/// rule's, naming those setbacks. None at or above the least: no setback builds, refused as
/// [`BlendRefusal::SetbackUncertified`] by the condition the corner's own setbacks fail (at a
/// smaller one it may be the other). A trial whose
/// vertices are not placed counts as failing, which again can only make the scale named
/// smaller; whether the fill certifies there is the fill's to say when that setback is asked.
/// Returns the fitted springs where both checks hold. If the ends cannot make a spring,
/// the fill reports that construction error itself.
#[allow(clippy::too_many_arguments)]
fn springs_refusal<S: SetbackSolvers>(
    k: &Kernel,
    target: &Brep,
    pseudo: &mut FilletBrep,
    corner: &mut FilletCorner,
    solvers: &mut S,
    planes: &CornerPlanes,
    fills: &[SetBackFill],
    tol: f64,
) -> Result<core::result::Result<FittedSprings, SetbackRefusal>> {
    let at_base = springs_at_setback(k, target, pseudo, corner, planes, tol)?;
    let (why, test, none, none_why, rule) = match at_base {
        Springs::Clear(fit) => return Ok(Ok(fit)),
        Springs::Unmade => return Ok(Ok(FittedSprings::default())),
        Springs::Leave => (
            SPRING_LEAVES,
            SetbackTooLongWhy::SpringLeaves,
            "Fillet Error: no setback at or above where the rails cross keeps the setback corner's spring curves on their faces",
            SetbackUncertifiedWhy::SpringLeaves,
            "the rule's setbacks take a setback corner's spring curve off its face (it comes within the tolerances of another edge of the face, or is not shown not to): setbacks of",
        ),
        Springs::Holds => (
            PIECE_HOLDS,
            SetbackTooLongWhy::PieceHoldsEdge,
            "Fillet Error: no setback at or above where the rails cross keeps the setback corner's spring curves on their faces and takes no other edge or loop of a face",
            SetbackUncertifiedWhy::PieceHoldsEdge,
            "the rule's setbacks take a piece out of a face at the setback corner that holds another edge or loop of the face (or is not shown not to): setbacks of",
        ),
    };
    let checked = || defect(OP_FILL, WHY_CHECKED);
    let vtx = corner.vertex.ok_or_else(checked)?;
    let asked = set_back_fill_of(fills, vtx);
    let sb = corner.setback.as_ref().ok_or_else(checked)?;
    let base = sb.setbacks.clone();
    if sb.least.len() != base.len() {
        return Err(bad_input(OP_FILL, CornerInput::EventMalformed, None));
    }
    let mut least_scale: f64 = 0.0;
    for (&l, &s) in sb.least.iter().zip(&base) {
        least_scale = smax(least_scale, l / s);
    }
    let growth = Growth {
        k,
        target,
        planes,
        tol,
        most: vec![BIG_DOUBLE; base.len()],
        base,
        ordered_planar_g1: false,
        lift_springs: false,
        model_grown: false,
        rail_bound: None,
    };
    let fit = largest_clear_scale(&growth, least_scale, |scale| {
        Ok(match growth.place(pseudo, corner, solvers, scale)? {
            Some(_) => !matches!(
                springs_at_setback(k, target, pseudo, corner, planes, tol)?,
                Springs::Clear(_)
            ),
            None => true,
        })
    })?;
    let Some(fit) = fit else {
        return Ok(Err(SetbackRefusal::none_certified(
            none,
            Some(vtx),
            none_why,
        )));
    };
    if let Some(a) = asked {
        return Ok(Err(setback_too_long(a, vtx, fit * a.setback, why, test)));
    }
    let list: Vec<String> = growth.base.iter().map(|&s| fmt_g(fit * s)).collect();
    Ok(Err(SetbackRefusal::not_built(format!(
        "Fillet Error: {rule} {} keep every spring curve on its face{}",
        list.join(", "),
        if test == SetbackTooLongWhy::PieceHoldsEdge {
            " and take no other edge or loop of a face"
        } else {
            ""
        }
    ))))
}

/// A setback asked at `vtx` that, with its ease, does not fit (`why`): refused, naming
/// `largest`, below which one fits ([`BlendRefusal::SetbackTooLong`]).
fn setback_too_long(
    a: SetBackFill,
    vtx: VertexId,
    largest: f64,
    why: &str,
    test: SetbackTooLongWhy,
) -> SetbackRefusal {
    SetbackRefusal::no_room(
        format!(
            "Fillet Error: a setback of {} (with its ease, {}) {why}: a setback below {} fits",
            fmt_g(a.setback),
            fmt_g(a.setback + a.ease),
            fmt_g(largest)
        ),
        None,
    )
    .typed(BlendRefusal::SetbackTooLong {
        vertex: vtx,
        largest,
        why: test,
    })
}

/// The refusal of a corner whose setbacks reach past where a far corner cuts a round's
/// rail, `reach` ([`Gathered::PastRails`]) along the corner's edges from the vertex
/// (solidcore#2835): one asked for names the largest that fits with its ease, `reach` less
/// the ease, which builds.
fn past_rails(asked: Option<SetBackFill>, vtx: VertexId, reach: f64) -> SetbackRefusal {
    let Some(a) = asked else {
        return SetbackRefusal::not_built(format!(
            "Fillet Error: the setback corner's setbacks reach past where a far corner cuts a round: a setback below {} fits",
            fmt_g(reach)
        ));
    };
    setback_too_long(
        a,
        vtx,
        reach - a.ease,
        "reaches past where a far corner cuts a round",
        SetbackTooLongWhy::PastRails,
    )
}

/// The refusal of a setback `asked` at `vtx` that overlaps on an edge, `over` the largest
/// that does not ([`SetbackCorner::asked_overlap`]), once the blends' ends are `gathered`
/// (#13649): where a far corner cuts a round's rail so near the vertex that a setback at
/// `over` with its ease is past that cut by more than `tol` (refused there,
/// [`Gathered::PastRails`]), it names the rails' reach less the ease ([`past_rails`]), else
/// `over` ([`overlap_refusal`]). Ends not gathered, or far vertices not placed, show no cut:
/// `over`, which the rails test may then refuse when asked, as on main before #13649.
fn overlap_or_past_rails(
    asked: SetBackFill,
    vtx: VertexId,
    over: f64,
    gathered: &Gathered,
    tol: f64,
) -> SetbackRefusal {
    let reach = match gathered {
        Gathered::Ends(_, _, reaches) => reaches.iter().fold(BIG_DOUBLE, |m, &r| smin(m, r)),
        Gathered::PastRails { reach } => *reach,
        Gathered::Refused(_) | Gathered::Unplaced => BIG_DOUBLE,
    };
    if over + asked.ease > reach + tol {
        past_rails(Some(asked), vtx, reach)
    } else {
        overlap_refusal(vtx, asked.setback, over)
    }
}

/// Whether a second thread can take the growth's first trial beside the named fill
/// ([`build_setback_fill`]): not on wasm, with at least two threads, and without a token
/// that counts or observes polls (an unjoined speculative trial would otherwise race on the
/// shared fuel or poll total). Either way the result is the same.
fn beside_threads(k: &Kernel) -> bool {
    !cfg!(target_arch = "wasm32")
        && !k
            .cancel_token()
            .is_some_and(crate::kernel::CancelToken::counts_polls)
        && std::thread::available_parallelism().map_or(1, usize::from) >= 2
}

/// The growth [`build_setback_fill`] runs where its fill at the setbacks themselves is not
/// certified ([`grow_curved`]), from the corner's setbacks, rooms and rails' reach as they
/// stand before any trial moves them, and the search's upper scale. `kind`: whether beside a
/// curved face, the fill's order, whether a planar G1 corner of unequal radii, whether the
/// model named its setback.
#[allow(clippy::too_many_arguments)] // the fill's own inputs
fn setback_growth<'a>(
    k: &'a Kernel,
    target: &'a Brep,
    planes: &'a CornerPlanes,
    corner: &FilletCorner,
    fills: &[SetBackFill],
    (vtx, n): (VertexId, usize),
    rail_reaches: &[f64],
    (curved, order, mixed_planar_g1, model_named): (bool, usize, bool, bool),
) -> Result<(Growth<'a>, f64)> {
    let asked = set_back_fill_of(fills, vtx);
    let tol = corner.approx_tol_3d;
    let sb = corner
        .setback
        .as_ref()
        .ok_or_else(|| defect(OP_FILL, WHY_CHECKED))?;
    if sb.room.len() != n || sb.setbacks.len() != n || rail_reaches.len() != n {
        return Err(bad_input(OP_FILL, CornerInput::EventMalformed, None));
    }
    let base = sb.setbacks.clone();
    let ease = asked.map_or(corner.ease_dist, |a| a.ease);
    // the G2 fill's least certifying setback can be far past the G1's twice
    // convention (the box corner's is about five radii, #13775): its growth
    // is bounded by each edge's room, asked for or not
    let mut most: Vec<f64> = base
        .iter()
        .zip(&sb.room)
        .zip(&planes.edges)
        .map(|((&b, &r), e)| {
            if asked.is_some() {
                BIG_DOUBLE
            } else {
                smax(b, r - 0.25 * e.radius)
            }
        })
        .collect();
    // the largest scale the rooms allow (the growth's search bound)
    let mut room_scale = f64::INFINITY;
    for (&b, &m) in base.iter().zip(&most) {
        if b > 0.0 {
            room_scale = room_scale.min(m / b);
        }
    }
    let hi_scale = if curved || order == 1 {
        2.0
    } else {
        room_scale
    };
    // the rails' reach bounds the growth as the room does (#13647): each edge's
    // certified reach from a far corner that cuts its round's rails, less the ease
    // (the least of them for every edge where the setback is asked for, one setback);
    // `rail_bound` is the least of those that holds a setback below twice it. Never
    // below the setback it grows from: `gather_ends` admits that one up to `tol` past
    // its reach, so the growth's range starts there.
    let mut rail_bound: Option<f64> = None;
    if ease.is_finite() {
        if asked.is_some() {
            // the setback it grows from: the one asked, or the model's grown one
            let from = base.iter().copied().fold(0.0, smax);
            let reach = rail_reaches.iter().copied().fold(BIG_DOUBLE, smin);
            let cap = smax(from, reach - ease);
            if reach < BIG_DOUBLE && cap < hi_scale * from {
                rail_bound = Some(cap);
                most.fill(cap);
            }
        } else {
            for ((m, &b), &reach) in most.iter_mut().zip(&base).zip(rail_reaches) {
                if reach < BIG_DOUBLE {
                    let limit = smax(b, reach - ease);
                    if limit < hi_scale * b && limit <= *m {
                        rail_bound = Some(rail_bound.map_or(limit, |r| smin(r, limit)));
                    }
                    *m = smin(*m, limit);
                }
            }
        }
    }
    let growth = Growth {
        k,
        target,
        planes,
        tol,
        ordered_planar_g1: mixed_planar_g1,
        lift_springs: false,
        model_grown: !curved && order == 1 && (!mixed_planar_g1 || model_named),
        base,
        most,
        rail_bound,
    };
    Ok((growth, hi_scale))
}

/// The growth's first trial (its next thousandth, [`grow_curved`]) placed and judged before
/// the fill at the model's named setbacks is known to be uncertified ([`build_setback_fill`]).
struct EarlyGrowth<'a> {
    growth: Growth<'a>,
    hi_scale: f64,
    /// The trial's verdict at 1.001, or its error.
    next: Result<bool>,
}

/// Try a grown fill with the spring check selected by the growth.
#[allow(clippy::too_many_arguments)]
fn grow_and_finish_cylindrical<S: SetbackSolvers>(
    growth: &Growth<'_>,
    pseudo: &mut FilletBrep,
    corner: &mut FilletCorner,
    solvers: &mut S,
    asked: Option<SetBackFill>,
    hi_scale: f64,
    order: usize,
) -> Result<core::result::Result<(), SetbackRefusal>> {
    let (ends, springs) =
        match grow_curved(growth, pseudo, corner, solvers, asked, true, hi_scale, None)? {
            Ok(grown) => grown,
            Err(refusal) => return Ok(Err(refusal)),
        };
    finish_cylindrical_fill(
        growth,
        pseudo,
        corner,
        order,
        &ends,
        springs,
        &mut FillStats::default(),
    )
}

fn finish_cylindrical_fill(
    growth: &Growth<'_>,
    pseudo: &mut FilletBrep,
    corner: &mut FilletCorner,
    order: usize,
    ends: &Ends,
    springs: FittedSprings,
    stats: &mut FillStats,
) -> Result<core::result::Result<(), SetbackRefusal>> {
    let rounds = rounds_of(&ends.0, &ends.1);
    let fill = match fill_hole_with_spring_lifts(
        growth.k,
        &growth.planes.planes,
        &rounds,
        order,
        growth.tol,
        true,
        &springs.lifts,
        stats,
    ) {
        Ok(fill) => fill,
        Err(refusal) => return Ok(Err(fill_refused(&refusal))),
    };
    finish_setback_fill(
        growth.k,
        growth.target,
        pseudo,
        corner,
        growth.planes,
        &rounds,
        springs,
        fill,
        false,
        true,
    )
}

fn fill_refused(refusal: &crate::blend::blend_setback::Refusal) -> SetbackRefusal {
    SetbackRefusal::not_built(
        refusal
            .reason
            .unwrap_or("Fillet Error: the setback corner's hole cannot be filled"),
    )
}

/// Try the original spring, fill, and growth before searching for a lift.
/// Both paths start at the same setbacks and use the same rail bounds.
#[allow(clippy::too_many_arguments)]
fn fill_cylindrical_setback<S: SetbackSolvers>(
    mut growth: Growth<'_>,
    pseudo: &mut FilletBrep,
    corner: &mut FilletCorner,
    solvers: &mut S,
    fills: &[SetBackFill],
    hi_scale: f64,
    order: usize,
    ends: &Ends,
) -> Result<core::result::Result<(), SetbackRefusal>> {
    let Growth {
        k,
        target,
        planes,
        tol,
        ..
    } = growth;
    let vertex = corner.vertex.ok_or_else(|| defect(OP_FILL, WHY_CHECKED))?;
    let asked = set_back_fill_of(fills, vertex);
    let original = match springs_on_faces(k, target, pseudo, corner, planes, tol, false)? {
        Springs::Clear(fit) => Some(fit),
        Springs::Unmade => Some(FittedSprings::default()),
        Springs::Leave | Springs::Holds => None,
    };
    let mut restored_ends = None;
    let original_refusal = if let Some(springs) = original {
        let mut stats = FillStats::default();
        let Err(refusal) =
            finish_cylindrical_fill(&growth, pseudo, corner, order, ends, springs, &mut stats)?
        else {
            return Ok(Ok(()));
        };
        if stats.uncertified {
            let Err(refusal) = grow_and_finish_cylindrical(
                &growth, pseudo, corner, solvers, asked, hi_scale, order,
            )?
            else {
                return Ok(Ok(()));
            };
            restored_ends = Some(
                growth
                    .place(pseudo, corner, solvers, 1.0)?
                    .ok_or_else(|| unbuildable(OP_FILL, CornerStep::SetbackGrowthUnplaced))?,
            );
            Some(refusal)
        } else {
            Some(refusal)
        }
    } else {
        None
    };

    let lifted = match springs_refusal(k, target, pseudo, corner, solvers, planes, fills, tol)? {
        Ok(fit) => fit,
        Err(refusal) => return Ok(Err(refusal)),
    };
    growth.lift_springs = !lifted.lifts.is_empty();
    if let Some(refusal) = original_refusal.filter(|_| !growth.lift_springs) {
        return Ok(Err(refusal));
    }
    let mut stats = FillStats::default();
    let ends = restored_ends.as_ref().unwrap_or(ends);
    let result = finish_cylindrical_fill(&growth, pseudo, corner, order, ends, lifted, &mut stats)?;
    if result.is_err() && stats.uncertified {
        return grow_and_finish_cylindrical(
            &growth, pseudo, corner, solvers, asked, hi_scale, order,
        );
    }
    Ok(result)
}

/// `SmBlendCorner::BuildSetBackFill` (the fork's 61547af, 1506e2f): the Setback's fill
/// ([`fill_hole`](crate::blend::blend_setback::fill_hole)), from the blends' surfaces at their end sections, and from it the base
/// points and the spring curves' halves. `Ok(Err(refusal))` where the fill is refused (its
/// reason noted), where the setbacks reach past a far corner's cut on a round's rail
/// ([`past_rails`]), where the setback asked overlaps on an edge
/// ([`overlap_or_past_rails`]), where it stands past a face ([`containment`], certified) farther than the
/// corner's tolerance, or where the rule's setbacks overflowed. Beside a curved face
/// (solidcore#2343, the fork's 37c9e1d) a fill refused as uncertified grows its setbacks
/// with the real rounds (`grow_curved`, placing the setback vertices again through
/// `solvers`), and one not certified on the material's side of its curved faces is refused.
/// `fills`: the executive's set-back fills (`GetSetBackFill`).
///
/// # Errors
///
/// `SM_ERR` where the corner's topology is not the Setback's, a setback vertex is not
/// processed or the fill does not match it; [`SolidError::null_pointer`] where the fork
/// dereferences missing geometry (`NER`); those of the queries.
#[allow(clippy::too_many_lines)] // the fork's one function
pub fn build_setback_fill<S: SetbackSolvers>(
    k: &Kernel,
    target: &Brep,
    pseudo: &mut FilletBrep,
    corner: &mut FilletCorner,
    solvers: &mut S,
    fills: &[SetBackFill],
) -> Result<core::result::Result<(), SetbackRefusal>> {
    let all = corner
        .all_eus
        .clone()
        .ok_or_else(|| bad_input(OP_FILL, CornerInput::RingNotSet, None))?;
    let missing_setback = || {
        corner_input(OP_FILL, CornerInput::EventNotSet, None)
            .with_status(SM_ERR)
            .into_error()
    };
    let sb = corner.setback.as_ref().ok_or_else(missing_setback)?;
    if sb.overflows {
        return Ok(Err(SetbackRefusal::no_room(
            "Fillet Error: the rounds beside an edge at a setback corner cross past the room on that edge: the blends are larger than their faces allow",
            None,
        )));
    }
    let asked_overlap = sb.asked_overlap;
    let n = all.len();
    if corner.vertices.len() != 3 * n || corner.edges.len() != 3 * n {
        return Err(bad_input(OP_FILL, CornerInput::TopologyMismatch, None));
    }
    let vtx = corner
        .vertex
        .ok_or_else(|| bad_setup(OP_FILL, FilletSetUp::CornerVertex, None))?;
    let tol = corner.approx_tol_3d;
    let (convex, order) = (sb.convex, sb.fill_order);
    let Some((planes, curved)) = corner_faces(k, target, vtx, &all, &*solvers, tol, convex)? else {
        // ClassifySetBack found them
        return Err(bad_input(OP_FILL, CornerInput::FaceNotAsClassified, None));
    };

    // each blend at its end section
    let gathered = gather_ends(k, target, pseudo, corner, &*solvers, &planes.faces, tol)?;
    if let Some(over) = asked_overlap {
        let asked = set_back_fill_of(fills, vtx).ok_or_else(|| defect(OP_FILL, WHY_CHECKED))?;
        return Ok(Err(overlap_or_past_rails(asked, vtx, over, &gathered, tol)));
    }
    let (surfaces, sides, rail_reaches) = match gathered {
        Gathered::Ends(surfaces, sides, reaches) => (surfaces, sides, reaches),
        Gathered::Refused(why) => return Ok(Err(SetbackRefusal::not_built(why))),
        Gathered::Unplaced => {
            return Err(SolidError::blend(
                OP_FILL,
                BlendFailure::EaseNotBuilt(EaseStop::SetbackVertexOffRail),
            ))
        }
        Gathered::PastRails { reach } => {
            return Ok(Err(past_rails(set_back_fill_of(fills, vtx), vtx, reach)))
        }
    };
    // A corner left open is the Setback's hole, not filled (the fork's ef57570). G1: its face
    // curves are the spring curves, in closed form whatever a fill's heights: no fill is made
    // (OpenSetBackSprings). G2: they come from the fill's least-energy interior, no closed
    // form: the order-2 fill is made, its sides taken, and its patches handed to the caller.
    // (classify_setback makes no open corner beside a curved face.)
    let open = set_back_fill_of(fills, vtx).is_some_and(|a| a.open);
    if open && order == 1 {
        return open_setback_springs(pseudo, corner, &planes.planes, &planes.edges);
    }
    if curved && (0..planes.planes.len()).any(|f| uses_cylindrical_chord(&planes, f)) {
        let (growth, hi_scale) = setback_growth(
            k,
            target,
            &planes,
            corner,
            fills,
            (vtx, n),
            &rail_reaches,
            (curved, order, false, false),
        )?;
        return fill_cylindrical_setback(
            growth,
            pseudo,
            corner,
            solvers,
            fills,
            hi_scale,
            order,
            &(surfaces, sides),
        );
    }
    // beside a curved face, the spring curves stay inside their trimmed faces (#2343 (d))
    let mut fitted_springs = if curved {
        match springs_refusal(k, target, pseudo, corner, solvers, &planes, fills, tol)? {
            Ok(fit) => fit,
            Err(refusal) => return Ok(Err(refusal)),
        }
    } else {
        FittedSprings::default()
    };
    let mixed_planar_g1 = order == 1 && !curved && unequal_radii(&planes.edges);
    let (mut surfaces, mut sides) = if mixed_planar_g1 {
        let sb = corner.setback.as_ref().ok_or_else(missing_setback)?;
        order_round_ends(k, target, vtx, &planes, &sb.setbacks, (surfaces, sides))?
    } else {
        (surfaces, sides)
    };
    let mut stats = FillStats::default();
    let model_named = corner.setback.as_ref().and_then(|sb| sb.model_named);
    // a corner left open derives its face curves from the fill without building it, and
    // does not demand its convexity certificate. One the model named a setback for (a G1
    // corner between planes, never open) reads only whether some degree is certified: the
    // probe stops at the first that is (9, tried first) and builds no fill, where the fill
    // would go on to try 4..8 for the least degree; where none is, the probe has tried the
    // same degrees as the fill and refuses as it does.
    let named_fill = |stats: &mut FillStats| {
        fill_hole_probe(
            k,
            &planes.planes,
            &rounds_of(&surfaces, &sides),
            tol,
            &mut Probe {
                fill: true,
                certify_only: true,
                lower_beside: true,
                ..Probe::default()
            },
            stats,
        )
    };
    // the setback the model named, as it stands before any trial of the growth moves it
    let named_dist = corner.set_back_dist;
    // Where that fill is not certified, the growth's first trial is its next thousandth
    // (`grow_curved`). With a second thread, that trial runs beside the fill: its `place`
    // first (it moves the setback vertices through `solvers`, which the fill does not read:
    // the fill reads only the ends gathered above), then its verdict on a worker
    // ([`Kernel::spawn_beside`]) while the fill runs here. Where the fill is uncertified, the
    // growth goes on from the same state and verdict as the trial run after it would leave;
    // where the fill certifies or is refused, the trial is dropped unread and the corner is
    // refused from the setback named before the trial moved it, which ends the session (its
    // pseudo B-rep and solvers unread). One thread or wasm: in turn, as before.
    let mut early = None;
    let first = if model_named.is_some() && !curved && order == 1 && beside_threads(k) {
        match setback_growth(
            k,
            target,
            &planes,
            corner,
            fills,
            (vtx, n),
            &rail_reaches,
            (curved, order, mixed_planar_g1, true),
        ) {
            Ok((growth, hi_scale)) => {
                let (first, next) = match growth.place(pseudo, corner, solvers, 1.001) {
                    Ok(Some(ends)) => {
                        let (faces, theirs) = (planes.planes.clone(), ends.clone());
                        let trial = k.spawn_beside(move |view| {
                            trial_certifies(view, &faces, tol, &theirs, &[])
                        });
                        let first = named_fill(&mut stats);
                        // the trial is read only where the fill is uncertified: else it is
                        // dropped, and stops (the corner is refused, below)
                        let next = if first.is_err() && stats.uncertified {
                            // its thread not started or not finished: the trial here
                            trial.join().unwrap_or_else(|| {
                                trial_certifies(k, &planes.planes, tol, &ends, &[])
                            })
                        } else {
                            Ok(false)
                        };
                        (first, next)
                    }
                    Ok(None) => (named_fill(&mut stats), Ok(false)),
                    Err(e) => (named_fill(&mut stats), Err(e)),
                };
                early = Some(EarlyGrowth {
                    growth,
                    hi_scale,
                    next,
                });
                first
            }
            // the growth set up after the fill refuses the same way, where it is reached
            Err(_) => named_fill(&mut stats),
        }
    } else if model_named.is_some() {
        named_fill(&mut stats)
    } else {
        fill_hole_counted(
            k,
            &planes.planes,
            &rounds_of(&surfaces, &sides),
            order,
            tol,
            !open,
            &mut stats,
        )
    };
    // whether the fill that builds is certified convex
    let mut certified = false;
    // asked too short by the model's certificate, and its fill on the real rounds is
    // certified at the setback the model named: refused naming that one
    if let (Ok(_), Some(asked)) = (&first, model_named) {
        let builds = named_dist;
        let refusal = SetbackRefusal::no_room(
            format!(
                "Fillet Error: a setback of {} is too short for the setback corner's fill to stay convex: a setback of {} builds it",
                fmt_g(asked),
                fmt_g(builds)
            ),
            Some(builds),
        );
        return Ok(Err(refusal.typed(BlendRefusal::SetbackTooShort {
            vertex: vtx,
            least: builds,
            why: SetbackTooShortWhy::ConvexFill,
        })));
    }
    let fill = match first {
        Ok(fill) => {
            certified = true;
            fill
        }
        // an uncertified fill grows its setbacks to the least that certifies, with the
        // real rounds: beside a curved face (its ruling (a) certificate), for the G2
        // planar corner (its convexity certificate, #13775), and for the G1 planar corner
        // whose setbacks were grown before the fill on the model's rounds (certified_scale)
        // where its real rounds' fill is not certified there (the r5 box corner asked
        // 5.935005935, the least the model certifies past its rails' crossing)
        Err(refusal) if !stats.uncertified => return Ok(Err(fill_refused(&refusal))),
        // the G2 planar corner's certificate is a degree preference at the setbacks the
        // rule gave: where no degree certifies, the fill without the certificate builds
        // as it always did (the owner's requirement: a corner the kernel built before
        // stays built; the growth that would change the setbacks is a separate
        // question, #13775)
        Err(_) if !curved && order == 2 => match fill_hole_counted(
            k,
            &planes.planes,
            &rounds_of(&surfaces, &sides),
            order,
            tol,
            false,
            &mut stats,
        ) {
            Ok(fill) => fill,
            Err(_) => {
                return Ok(Err(SetbackRefusal::not_built(
                    "Fillet Error: the setback corner's hole cannot be filled",
                )))
            }
        },
        Err(_) => {
            let asked = set_back_fill_of(fills, vtx);
            let (growth, hi_scale, next_done) = if let Some(early) = early {
                (early.growth, early.hi_scale, Some(early.next))
            } else {
                let (growth, hi_scale) = setback_growth(
                    k,
                    target,
                    &planes,
                    corner,
                    fills,
                    (vtx, n),
                    &rail_reaches,
                    (curved, order, mixed_planar_g1, model_named.is_some()),
                )?;
                (growth, hi_scale, None)
            };
            let ((grown_surfaces, grown_sides), grown_springs) = match grow_curved(
                &growth, pseudo, corner, solvers, asked, curved, hi_scale, next_done,
            )? {
                Ok(grown) => grown,
                Err(refusal) => return Ok(Err(refusal)),
            };
            // Make the grown fill as a corner asked for those setbacks would make it.
            surfaces = grown_surfaces;
            sides = grown_sides;
            fitted_springs = grown_springs;
            match fill_hole_counted(
                k,
                &planes.planes,
                &rounds_of(&surfaces, &sides),
                order,
                tol,
                !open,
                &mut stats,
            ) {
                Ok(fill) => {
                    certified = true;
                    fill
                }
                Err(refusal) => return Ok(Err(fill_refused(&refusal))),
            }
        }
    };
    finish_setback_fill(
        k,
        target,
        pseudo,
        corner,
        &planes,
        &rounds_of(&surfaces, &sides),
        fitted_springs,
        fill,
        open,
        certified,
    )
}

/// Verify the fill and its extracted spring curves before changing the corner.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)]
fn finish_setback_fill(
    k: &Kernel,
    target: &Brep,
    pseudo: &mut FilletBrep,
    corner: &mut FilletCorner,
    planes: &CornerPlanes,
    rounds: &[Round<'_>],
    fitted_springs: FittedSprings,
    fill: Fill,
    open: bool,
    certified: bool,
) -> Result<core::result::Result<(), SetbackRefusal>> {
    let sb = corner
        .setback
        .as_ref()
        .ok_or_else(|| defect(OP_FILL, WHY_CHECKED))?;
    let (convex, order) = (sb.convex, sb.fill_order);
    let n = planes.faces.len();
    let tol = corner.approx_tol_3d;
    let vtx = corner
        .vertex
        .ok_or_else(|| bad_setup(OP_FILL, FilletSetUp::CornerVertex, None))?;

    if fill.patches.len() != 2 * n || fill.face.len() != n {
        return Err(defect(OP_FILL, WHY_FILL_SHAPE));
    }
    let shape = || missing_defect(OP_FILL, WHY_FILL_SHAPE);
    let three = || missing_defect(OP_FILL, WHY_VERTICES_CHECKED);
    // (an open corner keeps no fill: no containment, and no definition of its patches)
    let worst = if open {
        None
    } else {
        let worst = containment_kept(k, &fill, &planes.planes, tol)?;
        if worst == f64::INFINITY {
            return Ok(Err(SetbackRefusal::not_built(
                "Fillet Error: the setback corner's fill is not certified to stay on the material's side of its curved faces, or off the kept part of a face where a convex and a concave round meet",
            )));
        }
        if worst > tol {
            return Ok(Err(SetbackRefusal::not_built(format!(
                "Fillet Error: the setback corner's fill stands {} past a face it meets",
                fmt_g(worst)
            ))));
        }
        Some(worst)
    };

    // the base points: interior part q's corner (1, 1) on its face
    let mut bases = vec![None; n];
    for q in 0..n {
        let f = *fill.face.get(q).ok_or_else(shape)?;
        if f >= n {
            return Err(defect(OP_FILL, WHY_FILL_SHAPE));
        }
        let part = fill.patches.get(n + q).ok_or_else(shape)?;
        let base = part.evaluate_point(part.natural_uv_domain().max())?;
        let bv = *corner.vertices.get(3 * f + 1).ok_or_else(three)?;
        *bases.get_mut(f).ok_or_else(shape)? = Some((bv, base));
    }

    // the spring curves' halves: of the setback patches' sides on the faces (v = 0, 1, u
    // from the blend's end to the base point), the one from that rail end to that base point
    let spring_uncertified = || {
        SetbackRefusal::not_built(
        "Fillet Error: the built cylindrical spring cannot be certified inside its trimmed face",
    )
    };
    let mut curves = Vec::new();
    for (f, base) in bases.iter().enumerate() {
        let (_, base_pt) = (*base).ok_or_else(shape)?;
        let certify_trim = !fitted_springs.lifts.is_empty() && uses_cylindrical_chord(planes, f);
        let mut actual = [Vec::new(), Vec::new()];
        for kk in 0..2 {
            let e = *corner.edges.get(3 * f + kk).ok_or_else(three)?;
            let rail_end = *corner
                .vertices
                .get(3 * f + if kk == 0 { 0 } else { 2 })
                .ok_or_else(three)?;
            if !pseudo.fillet_vertex(rail_end)?.is_processed() {
                return Err(bad_input(
                    OP_FILL,
                    CornerInput::VertexNotProcessed,
                    Some(EntityRef::Vertex(rail_end)),
                ));
            }
            let rail_pt = pseudo.vertex_point(rail_end)?;
            let mut best = None;
            let mut best_off = BIG_DOUBLE;
            for m in 0..n {
                let next = if m + 1 == n { 0 } else { m + 1 };
                for (ee, face_index) in [m, next].into_iter().enumerate() {
                    if fill.face.get(face_index).copied() != Some(f) {
                        continue;
                    }
                    let patch = fill.patches.get(m).ok_or_else(shape)?;
                    let dom = patch.natural_uv_domain();
                    let v = if ee == 0 { dom.min().y } else { dom.max().y };
                    let at_end = patch.evaluate_point(Point2::new(dom.min().x, v))?;
                    let inner = patch.evaluate_point(Point2::new(dom.max().x, v))?;
                    let off = smax(at_end.distance(rail_pt), inner.distance(base_pt));
                    if off >= best_off {
                        continue;
                    }
                    let iso = patch.create_iso_parametric_curve(
                        k,
                        SurfParamType::V,
                        v,
                        IsoCurveOptions {
                            domain: Some(dom),
                            uv_iso_curve: false,
                        },
                    )?;
                    best = Some(iso.curve);
                    best_off = off;
                }
            }
            // no side within reach of the rail end and base point at all
            let mut best = best.ok_or_else(|| {
                unbuildable_missing(OP_FILL, CornerStep::SetbackSpringSideOffRailEnd)
            })?;
            if best_off > tol {
                // the fill's spring side ends where the blend's section meets the face
                return Err(unbuildable(
                    OP_FILL,
                    CornerStep::SetbackSpringSideOffRailEnd,
                ));
            }
            if kk == 1 {
                // B-S: from the base point to the rail end
                let ivl = best.natural_interval();
                best.reverse_parameterization(&ivl)?;
            }
            // a side whose weights are all one weight is the polynomial it is (the fill's
            // face curves on planar faces: one polynomial span, which a caller's polynomial
            // patch holds exactly; the fork's ef57570)
            one_weight_polynomial(&mut best)?;
            let best = Curve::from(best);
            if certify_trim {
                let Some(spans) = on_face::bezier_pieces(k, &best)? else {
                    return Ok(Err(spring_uncertified()));
                };
                let Ok([mut half]) = <[_; 1]>::try_from(spans) else {
                    return Ok(Err(spring_uncertified()));
                };
                let [from_p, from_q] = &mut actual;
                if kk == 0 {
                    *from_q = half;
                } else {
                    half.reverse(); // the proof reads each half from its rail end
                    *from_p = half;
                }
            }
            curves.push((e, best));
        }
        if certify_trim {
            // The analytic rail tangents guide the coefficient search. Certify the
            // actual iso-curves too, using the nets extracted from the built patches.
            let face = *planes.faces.get(f).ok_or_else(shape)?;
            let Some(trims) = spring_trims(k, target, face, vtx, tol, true)? else {
                return Ok(Err(spring_uncertified()));
            };
            let halves = actual.each_ref().map(Vec::as_slice);
            if !spring_clear(k, halves, &trims, 0.0)?
                || pieces_hold(k, target, pseudo, corner, planes, [(f, halves)], tol)?
                    != Decision::Clear
            {
                return Ok(Err(spring_uncertified()));
            }
        }
    }
    let FittedSprings {
        curves: springs,
        mut lifts,
    } = fitted_springs;
    if lifts.iter().all(|&lift| lift == 0.0) {
        lifts.clear();
    }
    let definition = match worst {
        Some(worst) => Some(keep_definition(
            k,
            &planes.planes,
            rounds,
            order,
            tol,
            convex,
            worst,
            &fill,
            certified,
            lifts,
        )?),
        _ => None,
    };
    for (vertex, point) in bases.into_iter().flatten() {
        pseudo.set_vertex_point(vertex, point)?;
        pseudo
            .fillet_vertex_mut(vertex)?
            .set_status(FilStatus::Processed);
    }
    for (edge, curve) in curves {
        set_edge_curve(pseudo.brep_mut(), edge, Some(curve))?;
    }
    if let Some(sb) = corner.setback.as_mut() {
        sb.fill = Some(fill);
        sb.definition = definition;
        sb.springs = springs;
    }
    Ok(Ok(()))
}

/// `SmBlendCorner::OpenSetBackSprings` (the fork's ef57570): an open G1 setback corner's
/// face curves, no fill. On face `f`, `P` is the rail end of the blend before it (`M_f`),
/// `Q` the blend after's (`S_f`), each rail a line parallel to its edge, `X` where they
/// cross (least squares). The parabola `(P, X, Q)`, a quadratic Bezier, is tangent to the
/// rails at `P` and `Q`; halved at `t = 1/2` it is `(P, (P + X) / 2, B)` and
/// `(B, (X + Q) / 2, Q)`, `B = (P + 2 X + Q) / 4` the base point. Each half is certified on
/// the face's plane (its control points) and tangent to its rail at its rail end (its first
/// leg along the rail), else refused.
fn open_setback_springs(
    pseudo: &mut FilletBrep,
    corner: &mut FilletCorner,
    planes: &[Face],
    edges: &[Edge],
) -> Result<core::result::Result<(), SetbackRefusal>> {
    let n = corner
        .all_eus
        .as_ref()
        .ok_or_else(|| missing_defect(OP_FILL, WHY_CHECKED))?
        .len();
    if corner.vertices.len() != 3 * n
        || corner.edges.len() != 3 * n
        || planes.len() != n
        || edges.len() != n
    {
        return Err(defect(
            OP_FILL,
            "the setback fill checked three corner vertices and edges per edge, and found a plane and an edge per ring edge use",
        ));
    }
    let nul = || missing_defect(OP_FILL, WHY_PER_EDGE);
    let three = || missing_defect(OP_FILL, WHY_VERTICES_CHECKED);
    let tol = corner.approx_tol_3d;
    for f in 0..n {
        let fv_m = *corner.vertices.get(3 * f).ok_or_else(three)?;
        let fv_b = *corner.vertices.get(3 * f + 1).ok_or_else(three)?;
        let fv_s = *corner.vertices.get(3 * f + 2).ok_or_else(three)?;
        for fv in [fv_m, fv_s] {
            if !pseudo.fillet_vertex(fv)?.is_processed() {
                return Err(bad_input(
                    OP_FILL,
                    CornerInput::VertexNotProcessed,
                    Some(EntityRef::Vertex(fv)),
                ));
            }
        }
        let p = pseudo.vertex_point(fv_m)?;
        let q = pseudo.vertex_point(fv_s)?;
        let dp = edges.get((f + n - 1) % n).ok_or_else(nul)?.away;
        let dq = edges.get(f).ok_or_else(nul)?.away;
        // X = P + a dP = Q + b dQ, by least squares on (dP, -dQ)
        let qp = q - p;
        let d11 = dp.dot(dp);
        let d12 = -dp.dot(dq);
        let d22 = dq.dot(dq);
        let r1 = dp.dot(qp);
        let r2 = -dq.dot(qp);
        let det = d11 * d22 - d12 * d12;
        #[allow(clippy::neg_cmp_op_on_partial_ord)] // the fork's `!( |det| > zero )`: NaN fails
        if !(det.abs() > EFF_ZERO) {
            // rails along one line: ClassifySetBack takes no two edges G1
            return Err(unbuildable(OP_FILL, CornerStep::OpenSetbackRailsParallel));
        }
        let a = (r1 * d22 - r2 * d12) / det;
        let x = p + dp * a;
        let base = (p + x * 2.0 + q) * 0.25;
        pseudo.set_vertex_point(fv_b, base)?;
        pseudo
            .fillet_vertex_mut(fv_b)?
            .set_status(FilStatus::Processed);
        let plane = planes.get(f).ok_or_else(nul)?;
        for kk in 0..2 {
            let e = *corner.edges.get(3 * f + kk).ok_or_else(three)?;
            // M-B: P to B; B-S: B to Q
            let points = if kk == 0 {
                [p, (p + x) * 0.5, base]
            } else {
                [base, (x + q) * 0.5, q]
            };
            let half = BSplineCurve::create_canonical(&CanonicalData {
                dim: 3,
                degree: 2,
                control_points: &points,
                form: BSplineCurveForm::Unspecified,
                knot_multiplicities: &[3, 3],
                knots: &[0.0, 1.0],
                knot_type: KnotType::Unspecified,
                weights: None,
                trim: None,
            })?;
            // certified: on the face's plane, tangent to its rail at its rail end
            let mut off: f64 = 0.0;
            for &pt in &points {
                off = smax(off, plane.normal.dot(pt - plane.point).abs());
            }
            let [p0, p1, p2] = points;
            let (leg, rail) = if kk == 0 {
                (p1 - p0, dp)
            } else {
                (p2 - p1, dq)
            };
            let leg_len = leg.length();
            let turn = if leg_len > 0.0 {
                leg.cross(rail).length() / (leg_len * rail.length())
            } else {
                1.0
            };
            if off > tol || turn > EFF_ZERO_SQRT {
                return Ok(Err(SetbackRefusal::not_built(format!(
                    "Fillet Error: an open setback corner's face curve leaves its face (by {}) or its rail's tangent (by {})",
                    fmt_g(off),
                    fmt_g(turn)
                ))));
            }
            set_edge_curve(pseudo.brep_mut(), e, Some(Curve::from(half)))?;
        }
    }
    if let Some(sb) = corner.setback.as_mut() {
        sb.open = true;
    }
    Ok(Ok(()))
}

/// `sm_SbOneWeightPolynomial` (the fork's ef57570): a curve whose weights are all one
/// weight is the polynomial it is, stored so (its points unchanged), as one polynomial span
/// a caller's polynomial patch holds exactly.
fn one_weight_polynomial(curve: &mut BSplineCurve) -> Result<()> {
    if !curve.is_rational()? {
        return Ok(());
    }
    let points = curve.control_points()?;
    let Some(w0) = points.first().map(|c| c.w) else {
        return Err(missing_defect(
            OP_FILL,
            "a rational B-spline curve has control points",
        ));
    };
    if points.iter().skip(1).any(|c| c.w != w0) {
        return Ok(());
    }
    curve.make_non_rational()
}

/// Not the fork (#2488): the fill's definition
/// ([`SetbackFill`]: the faces' planes, the rounds at their end sections, the rule's order
/// and tolerance, the corner's convexity and its containment), certified at once: it holds
/// the very numbers the rule made this fill from ([`SetbackFill::holds`]), or the rule run
/// again from it makes this fill, number for number, with its certificates
/// ([`SetbackFill::refill`]). Beside a curved face (#2343) its faces are the
/// quadrics they are, and after a growth its rounds are where the grown setbacks put them.
///
/// # Errors
///
/// `SM_ERR` where the rule run again does not make this fill; those of the definition and
/// of the rule.
#[allow(clippy::too_many_arguments)]
fn keep_definition(
    k: &Kernel,
    faces: &[Face],
    rounds: &[Round<'_>],
    order: usize,
    tol: f64,
    convex: bool,
    worst: f64,
    fill: &Fill,
    certified: bool,
    lifts: Vec<f64>,
) -> Result<Arc<SetbackFill>> {
    let definition = SetbackFill::create(k, faces, rounds, order, tol, convex, worst, certified)?
        .with_spring_lifts(lifts)?;
    // `fill` is the rule run on `faces` and `rounds` at `certified` (the caller fills with
    // the certificate exactly where it keeps the fill as certified), and its containment
    // `worst` is certified already: where the definition holds those inputs number for
    // number, its refill is that same call, so it is not run a second time
    if !definition.holds(faces, rounds, |a, b| same_nurb_form(k, a, b))?
        && !definition.is_fill(&definition.refill(k, certified)?, &fill.patches)
    {
        return Err(defect(
            OP_FILL,
            "the fill's definition, run again, rebuilds the fill's own patches",
        ));
    }
    Ok(Arc::new(definition))
}

/// `SmBlendCorner::CreateSetBackPatches` (the fork's 61547af): the fill's patches as faces
/// of the fillet B-rep, each bounded by its iso-curves: a setback patch by its end section
/// (`u = 0`), its sides on the faces (`v = 0, 1`) and the two halves of its inner curve
/// (`u = 1`, split at `v = 1/2`, where the spokes meet it); an interior part by its four
/// sides. Each surface joins `corner.surfaces` and its face `corner.surface_faces` (the
/// corner's patch faces for the stitch).
///
/// # Errors
///
/// [`SolidError::null_pointer`] without the fill or the fillet B-rep (`NER`); `SM_ERR`
/// where the fill has not `2 n` patches; those of the curves' and faces' construction.
pub fn create_setback_patches(
    corner: &mut FilletCorner,
    env: &mut CornerPatchEnv<'_, '_>,
) -> Result<()> {
    if corner.setback.as_ref().is_some_and(|sb| sb.open) {
        return Ok(()); // an open G1 corner: its hole is left (OpenSetBackSprings)
    }
    let n = corner
        .all_eus
        .as_ref()
        .ok_or_else(|| bad_input(OP_PATCHES, CornerInput::RingNotSet, None))?
        .len();
    let fill = corner
        .setback
        .as_mut()
        .ok_or_else(|| bad_input(OP_PATCHES, CornerInput::EventNotSet, None))?
        .fill
        .take()
        .ok_or_else(|| bad_input(OP_PATCHES, CornerInput::FacesNotBuilt, None))?;
    if fill.patches.len() != 2 * n {
        return Err(bad_input(OP_PATCHES, CornerInput::EventMalformed, None));
    }
    let definition = corner.setback.as_ref().and_then(|sb| sb.definition.clone());
    let fillet = env
        .fillet
        .as_mut()
        .ok_or_else(|| bad_input(OP_PATCHES, CornerInput::FilletBrepNotGiven, None))?;
    for (p, patch) in fill.patches.into_iter().enumerate() {
        let dom = patch.natural_uv_domain();
        let (u0, u1, v0, v1) = (dom.min().x, dom.max().x, dom.min().y, dom.max().y);
        let vm = 0.5 * (v0 + v1);
        // the loop counterclockwise in (u, v): each side its iso-curve over its natural
        // direction (the constant parameter, its value, the other's interval) and whether
        // the loop runs it backwards
        let mut sides: Vec<(SurfParamType, f64, f64, f64, bool)> =
            vec![(SurfParamType::V, v0, u0, u1, false)];
        if p < n {
            sides.push((SurfParamType::U, u1, v0, vm, false));
            sides.push((SurfParamType::U, u1, vm, v1, false));
        } else {
            sides.push((SurfParamType::U, u1, v0, v1, false));
        }
        sides.push((SurfParamType::V, v1, u0, u1, true));
        sides.push((SurfParamType::U, u0, v0, v1, true));
        let mut curves_3d = Vec::with_capacity(sides.len());
        let mut uv_curves = Vec::with_capacity(sides.len());
        let mut orients = Vec::with_capacity(sides.len());
        for &(iso, at, from, to, back) in &sides {
            let mut sub = Extent2d::new();
            if iso == SurfParamType::V {
                sub.set_min_max(Point2::new(from, at), Point2::new(to, at))?;
            } else {
                sub.set_min_max(Point2::new(at, from), Point2::new(at, to))?;
            }
            let mut curve = patch
                .create_iso_parametric_curve(
                    env.k,
                    iso,
                    at,
                    IsoCurveOptions {
                        domain: Some(sub),
                        uv_iso_curve: false,
                    },
                )?
                .curve;
            one_weight_polynomial(&mut curve)?;
            curves_3d.push(Some(Curve::from(curve)));
            let line = Line::create_line_segment(
                2,
                Point3::new(sub.min().x, sub.min().y, 0.0),
                Point3::new(sub.max().x, sub.max().y, 0.0),
                None,
            )?;
            uv_curves.push(Curve::from(line));
            orients.push(if back {
                OrientType::Opposite
            } else {
                OrientType::Same
            });
        }
        let input = FaceCurvesInput {
            loops: vec![curves_3d.len()],
            curves_3d: Some(curves_3d),
            uv_curves: Some(uv_curves),
            orientations: orients,
            loop_points: Vec::new(),
        };
        let mut surface = Surface::from(patch);
        if let Some(d) = &definition {
            surface.set_corner_definition(CornerDefinition::setback(Arc::clone(d), p)?);
        }
        let region = fillet.brep.infinite_region();
        let key_of = fillet.notify.key_of;
        let face_ref = |f| key_of(EntityRef::Face(f));
        let made = make_face_with_curves(
            env.k,
            fillet.brep,
            region,
            input,
            surface.clone(),
            &dom,
            OrientType::Same,
            None,
            &face_ref,
            &mut fillet.notify,
        )?;
        let face = made.face.ok_or_else(|| {
            missing_defect(
                OP_PATCHES,
                "making a setback patch's face returned no face, though the face construction succeeded",
            )
        })?;
        // the corner's patch faces (SmFilletCorner::GetPatchFaces, the stitch)
        corner.surfaces.push(surface);
        corner.surface_faces.push(face);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::blend::fillet_geom::p1::{FilletSolverId, FilletVertex};
    use crate::blend::fillet_solver::p1::FilletSolver;
    use crate::topology::Vertex;

    /// The share every edge has room for, by hand: rule's 15 on balls of 10, further 4.5. Rooms of
    /// 30 (27.5 less 15 is 12.5) take it whole; one of 19.75 leaves 2.25, half of it; one the
    /// rule's setback already fills leaves none; and unlike setbacks grow by one factor.
    #[test]
    fn a_lead_in_s_setbacks_grow_by_one_share_of_their_rooms() {
        let grown = |setbacks: [f64; 3], room: [f64; 3]| {
            let mut s = setbacks;
            go_further_back(&mut s, &room, &[10.0; 3]);
            s
        };
        let near = |a: [f64; 3], b: [f64; 3]| a.iter().zip(&b).all(|(a, b)| (a - b).abs() < 1e-12);
        assert!(near(grown([15.0; 3], [30.0; 3]), [19.5; 3]));
        assert!(near(grown([15.0; 3], [30.0, 19.75, 90.0]), [17.25; 3]));
        assert!(near(grown([15.0; 3], [30.0, 17.5, 90.0]), [15.0; 3]));
        assert!(near(
            grown([15.0, 20.0, 15.0], [90.0; 3]),
            [19.5, 26.0, 19.5]
        ));
    }

    struct UnplacedSetback;

    impl BallSolvers for UnplacedSetback {
        fn solver_of_edgeuse(&self, _: EdgeuseId) -> Result<Option<FilletSolverId>> {
            Err(SolidError::null_pointer("test"))
        }

        fn solver(&self, _: FilletSolverId) -> Result<&FilletSolver> {
            Err(SolidError::null_pointer("test"))
        }

        fn solver_type(&self, _: FilletSolverId) -> Result<FilletSolverType> {
            Err(SolidError::null_pointer("test"))
        }

        fn offset_radii_can_change(&self, _: FilletSolverId) -> Result<bool> {
            Err(SolidError::null_pointer("test"))
        }
    }

    impl SetbackSolvers for UnplacedSetback {
        fn calc_set_back_vert(
            &mut self,
            _: &Kernel,
            _: &Brep,
            pseudo: &mut FilletBrep,
            _: &FilletCorner,
            vertex: VertexId,
        ) -> Result<()> {
            pseudo
                .fillet_vertex_mut(vertex)?
                .set_status(FilStatus::SolverNotConverge);
            Ok(())
        }
    }

    /// The refusal of a growth whose setback vertices are placed at no scale, held by
    /// `rail_bound`, beside a curved face or not, and its corner's vertex.
    fn unplaced_growth(rail_bound: Option<f64>, curved: bool) -> (SetbackRefusal, VertexId) {
        let k = Kernel::default();
        let mut target = Brep::new();
        let vertex = target.add_vertex_record(Vertex::default()).unwrap();
        let mut pseudo = FilletBrep::new();
        let end_vertex = pseudo
            .brep_mut()
            .add_vertex_record(Vertex::default())
            .unwrap();
        let mut placed = FilletVertex::new(&k, None);
        placed.set_status(FilStatus::Processed);
        pseudo.insert_fillet_vertex(end_vertex, placed);
        let mut corner = FilletCorner::new(
            FilletCornerKind::NByTwo,
            Some(vertex),
            None,
            None,
            1e-5,
            1e-4,
        );
        corner.vertices = vec![end_vertex; 3];
        corner.setback = Some(SetbackCorner {
            setbacks: vec![1.0],
            ..SetbackCorner::default()
        });
        let planes = CornerPlanes {
            faces: Vec::new(),
            planes: vec![Face {
                kind: FaceKind::Cylinder,
                axis: Vec3::Z,
                radius: 10.0,
                ..Face::default()
            }],
            edges: vec![
                Edge {
                    away: Vec3::X,
                    radius: 1.0,
                    faces: [0, 0],
                },
                Edge {
                    away: Vec3::Y,
                    radius: 2.0,
                    faces: [0, 0],
                },
            ],
        };
        let growth = Growth {
            k: &k,
            target: &target,
            planes: &planes,
            tol: corner.approx_tol_3d,
            ordered_planar_g1: false,
            lift_springs: true,
            model_grown: false,
            base: vec![1.0],
            most: vec![1.25],
            rail_bound,
        };

        let Err(refusal) = grow_curved(
            &growth,
            &mut pseudo,
            &mut corner,
            &mut UnplacedSetback,
            None,
            curved,
            2.0,
            None,
        )
        .unwrap() else {
            panic!("a fill cannot certify without placed ends");
        };
        (refusal, vertex)
    }

    #[test]
    fn unplaced_growth_preserves_the_typed_rail_reach_refusal() {
        let reach = 1.25;
        let (refusal, vertex) = unplaced_growth(Some(reach), true);
        assert_eq!(
            refusal.refusal,
            Some(BlendRefusal::SetbackUncertifiedWithinRails { vertex, reach }),
            "{}",
            refusal.comment
        );
    }

    /// A growth that certifies no fill, the rails' reach not holding it (here no scale places
    /// the vertices), is refused at its vertex by the certificate asked for: convex between
    /// planes, else no more concave than the faces.
    #[test]
    fn growth_that_certifies_nothing_is_refused_at_its_vertex() {
        for (curved, why) in [
            (true, SetbackUncertifiedWhy::ConcaveFill),
            (false, SetbackUncertifiedWhy::ConvexFill),
        ] {
            let (refusal, vertex) = unplaced_growth(None, curved);
            assert_eq!(refusal.fit_setback, Some(0.0));
            assert_eq!(
                refusal.refusal,
                Some(BlendRefusal::SetbackUncertified { vertex, why }),
                "{}",
                refusal.comment
            );
        }
    }

    /// A box with its first edge's curve taken away, the edge and its start vertex.
    fn box_with_curveless_edge() -> (Brep, EdgeId, VertexId) {
        let mut k = Kernel::default();
        let mut b = crate::primitive::api_primitives::create_box(&mut k, Vec3::ZERO, 1.0, 1.0, 1.0)
            .unwrap();
        let e = b.edges().ids().next().unwrap();
        let v = edge::start_vertex(&b, e).unwrap().unwrap();
        b.edge_mut(e).unwrap().curve = None;
        (b, e, v)
    }

    /// An edge without a curve has no direction away from its vertex: the body's edge
    /// without a curve, named, with the null-pointer status the bare status had.
    #[test]
    fn an_edge_without_a_curve_is_named() {
        let (b, e, v) = box_with_curveless_edge();
        let err = away_from(&Kernel::default(), &b, e, v).unwrap_err();
        assert_eq!(err.blend_failure(), Some(&BlendFailure::EdgeWithoutCurve));
        assert_eq!(err.entity(), Some(EntityRef::Edge(e)));
        assert_eq!(err.operation(), OP_CLASSIFY);
        assert_eq!(
            crate::error::upstream_status(&err),
            Some(crate::error::SM_ERR_NULL_POINTER)
        );
    }
    use crate::blend::blend_setback::FaceKind;

    /// The rail of a ball of radius `r` rolling between `face` and the plane through `q` with
    /// unit normal `m` (its centre `c` at `r` from both, `sign` as in [`rail_direction`]),
    /// stepped `h` along the centre's curve (Newton on the two offsets, in the plane of their
    /// normals): the rail's point there.
    fn rail_point(face: &Face, c: Point3, m: Vec3, q: Point3, r: f64, sign: f64, h: f64) -> Point3 {
        let (_, n) = face.distance(c);
        let mut x = c + n.cross(m).unitize().unwrap() * h;
        for _ in 0..50 {
            let (df, nf) = face.distance(x);
            let dg = (x - q).dot(m);
            let (f1, f2) = (df + sign * r, dg + sign * r);
            // x += a nf + b m with nf . (a nf + b m) = -f1, m . (a nf + b m) = -f2
            let c12 = nf.dot(m);
            let det = 1.0 - c12 * c12;
            let a = (-f1 + c12 * f2) / det;
            let b = (-f2 + c12 * f1) / det;
            x += nf * a + m * b;
        }
        let (_, n) = face.distance(x);
        x + n * (sign * r)
    }

    /// `rail_direction` against the rail's direction by central differences, where the round
    /// runs obliquely to the face's principal directions (the other face a tilted plane), so
    /// that `normal_turn` turns it: a convex cylinder, a cone, a sphere, and a concave corner
    /// beside a bore (`sign` -1, the material outside the cylinder).
    #[test]
    fn a_rails_direction_in_closed_form_is_its_derivative() {
        let r = 1.5;
        let tilt = Vec3::new(0.3, 0.6, 0.74).unitize().unwrap();
        let quadric = |kind, slope: f64, side: f64| Face {
            point: Point3::ZERO,
            normal: Vec3::X,
            kind,
            axis: Vec3::Z,
            radius: 10.0,
            slope,
            side,
        };
        for (name, face, sign) in [
            ("cylinder", quadric(FaceKind::Cylinder, 0.0, 1.0), 1.0),
            ("cone", quadric(FaceKind::Cone, -0.4, 1.0), 1.0),
            ("sphere", quadric(FaceKind::Sphere, 0.0, 1.0), 1.0),
            ("bore", quadric(FaceKind::Cylinder, 0.0, -1.0), -1.0),
        ] {
            // a point of the face off its axis, its ball's centre, and the plane the ball
            // touches with normal `tilt`
            let p0 = Point3::new(6.0, 7.0, 2.0);
            let (d, n) = face.distance(p0);
            let p = p0 - n * d;
            let (_, n) = face.distance(p);
            let c = p - n * (sign * r);
            let q = c + tilt * (sign * r);
            let ours = rail_direction(&face, p, &Face::plane(q, tilt), q, r, sign).unwrap();
            let h = 1e-5;
            let fd = rail_point(&face, c, tilt, q, r, sign, h)
                - rail_point(&face, c, tilt, q, r, sign, -h);
            let fd = fd.unitize().unwrap();
            let turned = ours.cross(fd).length();
            // the centre's own direction differs from the rail's wherever the face is curved
            // across it: the test would not see a turn left out
            let centre_off = n.cross(tilt).unitize().unwrap().cross(fd).length();
            assert!(
                turned <= 1e-8,
                "{name}: closed form off the derivative by {turned}"
            );
            if face.kind != FaceKind::Sphere {
                assert!(
                    centre_off > 1e-3,
                    "{name}: the turn is not exercised ({centre_off})"
                );
            }
        }
    }

    #[test]
    fn beside_threads_is_disabled_when_polls_are_counted() {
        use crate::kernel::CancelToken;

        let mut k = Kernel::default();
        k.set_cancel_token(CancelToken::with_fuel(u64::MAX));
        assert!(!beside_threads(&k));

        k.set_cancel_token(CancelToken::after_polls(u64::MAX));
        assert!(!beside_threads(&k));

        let joined = CancelToken::new().either(&CancelToken::with_fuel(u64::MAX));
        k.set_cancel_token(joined);
        assert!(!beside_threads(&k));

        // A plain cancel token counts no polls, so it does not suppress the worker.
        k.set_cancel_token(CancelToken::new());
        let expected = !cfg!(target_arch = "wasm32")
            && std::thread::available_parallelism().map_or(1, usize::from) >= 2;
        assert_eq!(beside_threads(&k), expected);
    }
}
