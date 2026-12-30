//! The blend corner (the fork's `SmBlendCorner`): the corner events at a filleted vertex
//! with two blends of one convexity among three or four edges, a Turn (Mitred or Swept)
//! or a Join, and the exact mitre of two equal cylinders.
//!
//! Upstream: none (pinned SMLib builds these corners with `SmFilletNx2Corner`). The
//! fork's `source/SMLib/src/SmBlendCorner.cpp`, `source/SMLib/inc/SmBlendCorner.h`
//! (tangency-labs/smlib `f9b49d9`, `74e9beb`, `48a8a9f`, `32fd80a`; smlib#79 step 4; the End and the
//! Join, step 4d: `794946e`, `3e26f76`, `68e039c`, `543d25a`, `53c47b8`).
//!
//! | Rust                         | Fork                                        |
//! |------------------------------|---------------------------------------------|
//! | [`BlendCornerEvent`]         | `SmBlendCornerEvent`                        |
//! | [`BlendTurn`]                | `SmBlendTurn`                               |
//! | [`BlendCorner`]              | `SmBlendCorner`'s `m_eEvent`, `m_eTurn`     |
//! | [`BlendCorner::is_mitre_turn`] | `SmBlendCorner::IsMitreTurn`              |
//! | [`classify`]                 | `SmBlendCorner::Classify` (the Mitre part)  |
//! | [`exact_mitre_curve`]        | `SmBlendCorner::ExactMitreCurve`            |
//! | `foot_on_surface` (private)  | `sm_FootOnSurface`                          |
//! | `bernstein_product_21` (private) | `sm_BernsteinProduct21`                 |
//! | [`ball`]                     | the Ball (`ClassifyBall`, `BuildBallSurface`, `CreateBallPatch`; 79d4763, a6243fa, f8e6709, 4241a1b) |
//! | [`BlendEnd`], [`BlendCorner::is_end_on_end_face`] | `SmBlendEnd`, `IsEndOnEndFace` (53c47b8) |
//! | [`BlendCorner::is_closed_join`] | `IsClosedJoin` (543d25a) |
//! | [`BlendCorner::is_closed_turn`], [`FilletCorner::make_closed_turn_topology`] | not the fork's: a closed edge meeting itself at an angle, Mitred (#2349; replaces `SmFilletNx1ClosedCorner`) |
//! | [`FilletCorner::make_join_topology`] | `MakeJoinTopology`, `sm_JoinSides` (`SmBlendCornerJoin.cpp`, 68e039c, 543d25a) |
//! | `FilletBrep::calc_join_section` | `SmFilletVertex::CalcJoinSection` (543d25a) |
//! | `FilletBrep::calc_rail_int_end_surface` | `SmFilletVertex::CalcRailIntEndSurface` (`SmBlendCornerEnd.cpp`, 3e26f76) |
//! | `end_face_mitre` (crate)     | none: the Mitre turn at a vertex of four edges, ending on the end face between its side edges |
//! | [`mixed`]                    | the Mixed corner (`ClassifyMixed`, `MakeMixedTopology`, `CalcMixedVertGeom`, `CalcMixedEdgeGeom`, `CreateMixedPatches`; 6fd0411, 6e79de5, e1a2153) |
//! | [`on_face`]                  | none: a Setback's spring curve kept inside its trimmed face (solidcore#2343 (d)) |
//! | [`setback`]                  | the Setback (`ClassifySetBack`, `MakeSetBackTopology`, `BuildSetBackFill`, `CreateSetBackPatches`; 61547af, 1506e2f, f1d81f4) |
//! | [`swept`]                    | the Swept turn (`Classify`'s Swept part, `BuildSweptSurface`, `CreateSweptPatch`) |
//! | [`BlendChamferCorner`], [`chamfer`] | not the fork's: chamfers meeting at a vertex, closed by their planes (WR-716, #2345) |
//!
//! Deviations: the blend corner is not its own corner kind here. The fork's `SmBlendCorner`
//! builds the Join, the corners of four edges and the Mitre turn with the two-blend
//! construction moved unchanged from `SmFilletNx2Corner` (`74e9beb`; `48a8a9f` restructures
//! the Mitre turn of three edges bit for bit as before, per its notes), and everything that
//! keyed on `SM_FCR_N_x_2` keys on `SM_FCR_BLEND` one for one; so a blend corner is an
//! [`FilletCornerKind::NByTwo`](crate::blend::fillet_corner::p3::FilletCornerKind::NByTwo)
//! corner with [`FilletCorner::blend`] set, built by the existing Nx2 port. The End
//! (53c47b8) keeps the pinned corner kind whose construction it moved unchanged
//! (`NByOne`, `Open`, `Degenerate`) with `blend` set; every blend corner's type is
//! `SM_FCR_BLEND`, which is `FilletCornerType::NByTwo` here (WR-697). Out-params are return
//! values.

pub use crate::blend::blend_corner::event::{BlendCorner, BlendCornerEvent, BlendEnd, BlendTurn};
use crate::blend::blend_corner::patch::OP_EXACT;
pub(crate) use crate::blend::blend_corner::patch::{
    bernstein_product_21, foot_on_surface, foot_step, missing_defect, rational_span,
};
use crate::blend::fillet_corner::p1::{
    check_face_complimentary_corner_concavity, test_g1_continuity,
};
use crate::blend::fillet_corner::p3::FilletCorner;
use crate::blend::fillet_corner::topology::{
    check_tangential_edgeuse_at_parameter, check_tangential_edgeuse_at_vertex,
};
use crate::blend::fillet_exact::{classify_exact_blend, BlendQuadric, BlendSpine, QuadricKind};
use crate::blend::fillet_geom::p1::{
    FilletBrep, FilletEdgeType, FilletGeomId, FilletSolverId, FilletVertexType,
};
use crate::blend::fillet_geom::p4::set_edge_curve;
use crate::blend::fillet_solver::p1::{FilletSolverOps, FilletSurfaceGeneratorType};
use crate::curve::curve::Curve;
use crate::error::blend::{BlendFailure, CornerInput, CornerStep, FilletSetUp, SolverFailure};
use crate::error::{EntityRef, Failure, Result, SolidError, SM_ERR_NULL_POINTER};
use crate::geom::global_solver::SolverOperation;
use crate::intersect::surface_intersector::p1::SrfIndex;
use crate::kernel::Kernel;
use crate::math::det;
use crate::math::{Point2, Point3, Vec3, EFF_ZERO};
use crate::nurbs::b_spline_curve::p1::BSplineCurveForm;
use crate::nurbs::b_spline_curve::BSplineCurve;
use crate::surface::surface::p4::NoObject;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::face::p2 as face2;
use crate::topology::{edge, Brep, EdgeId, EdgeuseId, FaceId, VertexId};

pub mod ball;
pub mod chamfer;
pub mod crossing_ends;
pub mod end;
pub(crate) mod end_face_mitre;
pub use solidcore_kernel::blend::blend_corner::event;
pub mod join_gap;
pub mod mixed;
pub mod mixed_saddle;
pub use solidcore_kernel::blend::blend_corner::on_face;
pub use solidcore_kernel::blend::blend_corner::patch;
pub(crate) mod piece;
pub(crate) use solidcore_kernel::blend::blend_corner::proved_trim;
pub mod rollover;
pub mod section_mitre;
pub mod separate_ends;
pub mod setback;
pub mod step_ends;
pub mod support_ball;
pub mod swept;
pub mod tight_corner;
pub use solidcore_kernel::blend::blend_corner::tight_smooth;
pub use solidcore_kernel::blend::blend_corner::tight_spec;

const OP_CLASSIFY: &str = "blend::blend_corner::classify";
// The typed failures of the blend corner and its Swept turn and End (`swept`, `end`), each
// with the status of the `NER` or `SE` it replaces.

/// The [`Failure`] of `failure` at `entity` where there is one.
#[track_caller]
fn located(op: &'static str, failure: BlendFailure, entity: Option<EntityRef>) -> Failure {
    let failure = Failure::new(op, failure);
    match entity {
        Some(at) => failure.at(at),
        None => failure,
    }
}

/// Invalid input to `op`: the caller's corner, fillet B-rep or body is not what the corner's
/// construction reads (`input`), about `entity` where the check reads one, with the
/// default status of `input` ([`CornerInput::upstream_status`]). The entry points are
/// public and take a caller's corner.
#[track_caller]
fn bad_input(op: &'static str, input: CornerInput, entity: Option<EntityRef>) -> SolidError {
    located(
        op,
        BlendFailure::CornerInputInvalid { input, entity },
        entity,
    )
    .into_error()
}

/// [`bad_input`] with status `status`, where the site reports `input` otherwise than its
/// default.
#[track_caller]
fn bad_input_with(
    op: &'static str,
    input: CornerInput,
    entity: Option<EntityRef>,
    status: i32,
) -> SolidError {
    located(
        op,
        BlendFailure::CornerInputInvalid { input, entity },
        entity,
    )
    .with_status(status)
    .into_error()
}

/// Invalid input to `op`: a link of the caller's fillet structures that the corner reads is
/// not there (`part`), about `entity` where the check reads one; status
/// `SM_ERR_NULL_POINTER`.
#[track_caller]
fn bad_setup(op: &'static str, part: FilletSetUp, entity: Option<EntityRef>) -> SolidError {
    located(op, BlendFailure::FilletSetUpInvalid(part), entity).into_error()
}

/// Invalid input to `op`: the caller's fillet solver set-up lacks what the corner reads
/// (`cause`, [`BlendFailure::Solver`]), about `entity` where the check reads one; status
/// the cause's, `SM_ERR_NULL_POINTER`.
#[track_caller]
fn solver_input(op: &'static str, cause: SolverFailure, entity: Option<EntityRef>) -> SolidError {
    located(op, BlendFailure::Solver(cause), entity).into_error()
}

/// A face of the caller's body that the corner reads, `face`, has no surface: the caller's
/// input, [`BlendFailure::FaceHasNoSurface`] at the face, status `SM_ERR_NULL_POINTER`.
#[track_caller]
fn face_without_surface(op: &'static str, face: FaceId) -> SolidError {
    Failure::new(op, BlendFailure::FaceHasNoSurface)
        .with_status(SM_ERR_NULL_POINTER)
        .at(EntityRef::Face(face))
        .into_error()
}

/// An edge use of the caller's body or fillet B-rep, `edgeuse`, has no edge: the caller's
/// input, [`BlendFailure::EdgeUseWithoutEdge`] at the edge use, status
/// `SM_ERR_NULL_POINTER`.
#[track_caller]
fn edge_use_without_edge(op: &'static str, edgeuse: EdgeuseId) -> SolidError {
    SolidError::blend_at(
        op,
        BlendFailure::EdgeUseWithoutEdge,
        EntityRef::Edgeuse(edgeuse),
    )
}

/// An edge of the caller's body, `edge`, has no curve: the caller's input,
/// [`BlendFailure::EdgeWithoutCurve`] at the edge, status `SM_ERR_NULL_POINTER`.
#[track_caller]
fn edge_without_curve(op: &'static str, edge: EdgeId) -> SolidError {
    SolidError::blend_at(op, BlendFailure::EdgeWithoutCurve, EntityRef::Edge(edge))
}

/// An edge use of the caller's body, `edgeuse`, has no face: the caller's input,
/// [`SolverFailure::EdgeUseWithoutFace`] at the edge use, status `SM_ERR_NULL_POINTER`.
#[track_caller]
fn edge_use_without_face(op: &'static str, edgeuse: EdgeuseId) -> SolidError {
    solver_input(
        op,
        SolverFailure::EdgeUseWithoutFace,
        Some(EntityRef::Edgeuse(edgeuse)),
    )
}

/// The corner has no construction at `step` (status `SM_ERR`).
#[track_caller]
fn unbuildable(op: &'static str, step: CornerStep) -> SolidError {
    SolidError::blend(op, BlendFailure::CornerUnbuildable(step))
}

/// [`unbuildable`] with status `status`, where the site reports `step` otherwise.
#[track_caller]
fn unbuildable_with(op: &'static str, step: CornerStep, status: i32) -> SolidError {
    Failure::new(op, BlendFailure::CornerUnbuildable(step))
        .with_status(status)
        .into_error()
}

/// How a fillet session's blend corners make their Turns ([`BlendTurn`] is one corner's).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum TurnChoice {
    /// Every Turn is Mitred (the default).
    #[default]
    Mitre,
    /// Every Turn is Swept (the fork's `SetSweptTurns`); a Turn the Swept construction does
    /// not build ([`swept::classify_swept`]) is refused with its reason.
    Swept,
    /// Each Turn is Swept where [`swept::classify_swept`] builds it (the rolling ball kept on
    /// the side edge: an exact torus) and Mitred where it does not. Decided once per corner,
    /// by that classification, before anything is built: a Turn it builds is never refused
    /// where a Mitre would have been made.
    Auto,
}

/// The two ways the blend corner closes chamfers meeting at a vertex
/// ([`chamfer`]), as [`BlendTurn`] is a Turn's.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum BlendChamferCorner {
    /// Each chamfer plane runs on until it meets the others: three meet at one point,
    /// pairwise along lines to it, and there is no corner face (the default).
    #[default]
    Mitre,
    /// One plane through the rails' crossings cuts the corner off: one new planar face.
    Facet,
}

/// `SmBlendCorner::Classify` without the Swept turn's checks
/// (`SmFilletExecutive::GetSweptTurns()` FALSE): the event at a filleted vertex with two
/// blended edge uses of one convexity among three or four (`all_eus`, the corner's ring).
/// A Join where their edges continue each other (G1 within `tangency_tol_deg`), or meet at
/// 5 degrees or less at a face corner of the other convexity, and every other edge of the
/// ring is a tangent edge (`IsTangentEdge`) within `tangency_tol_deg`, its faces at the vertex
/// within `join_tol_deg`; else a Turn, Mitred. Not
/// two solver edge uses among three or four: no event ([`BlendCornerEvent::None`]).
///
/// Not the fork's: a Join is one section both blends reach. Where an edge stands
/// between their faces on a side, that section ends where the rails cross it, and the two
/// balls there are one only where the faces meet tangentially: their centres stand a radius
/// off each face, so they lie the radius times the faces' angle apart. A sharp side edge
/// whose faces are tangent only at the vertex (a ruled loft's side edge at its circular rim)
/// is the Turn of `docs/generic-blend.md` §3.2: the blends meet on their crossing, a crease
/// running on from the side edge.
///
/// Not the fork's either: at the vertex the side edges' faces are tangent within
/// `join_tol_deg`, the angle below which the two blends' sections at the joint vertex stand
/// within the B-rep's intersection tolerance ([`join_within_xsect_tolerance_deg`]), not only
/// within the solvers' tangency tolerance (10 degrees by default) the fork reads. A sketch's
/// line running into an arc a degree off tangent leaves an upright edge whose faces meet at
/// that degree: the two balls stand the radius times it apart, one section there leaves a gap
/// the trim leaks through, and their mitre closes it.
///
/// # Errors
///
/// [`BlendFailure::NoVertexGiven`] without a vertex (`NER`),
/// [`BlendFailure::EdgeUseWithoutEdge`] for a ring edge use without an edge (status
/// `SM_ERR_NULL_POINTER`); those of the continuity, concavity and tangency tests.
pub fn classify(
    k: &Kernel,
    b: &mut Brep,
    vertex: Option<VertexId>,
    solver_eus: &[EdgeuseId],
    all_eus: &[EdgeuseId],
    tangency_tol_deg: f64,
    join_tol_deg: f64,
) -> Result<BlendCorner> {
    let mut out = BlendCorner::default();
    let vertex =
        vertex.ok_or_else(|| SolidError::blend(OP_CLASSIFY, BlendFailure::NoVertexGiven))?;
    let (&[eu1_, eu2_], 3 | 4) = (solver_eus, all_eus.len()) else {
        return Ok(out);
    };
    // a Join: the blends continue each other, or, at a face corner of the other
    // convexity, meet at 5 degrees or less (they blend there: no mitre so thin)
    let e1 = eu1::edge(b, eu1_)?;
    let e2 = eu1::edge(b, eu2_)?;
    let (g1, angle) = test_g1_continuity(k, b, Some(vertex), e1, e2, tangency_tol_deg)?;
    let angle_deg = angle.unwrap_or(90.0);
    let continuing = g1
        || (angle_deg <= 5.0
            && check_face_complimentary_corner_concavity(k, b, vertex, eu1_, eu2_, None)?);
    // with a sharp edge between their faces the blends' balls where their rails cross it are
    // two, so they turn there
    out.event = if continuing
        && side_edges_tangent(
            k,
            b,
            vertex,
            solver_eus,
            all_eus,
            tangency_tol_deg,
            join_tol_deg,
        )? {
        BlendCornerEvent::Join
    } else {
        BlendCornerEvent::Turn
    };
    Ok(out)
}

/// The angle (degrees) below which two blends of sizes up to `size` may share one section (a
/// Join) in a B-rep of intersection tolerance `xsect_tol` (#16627).
///
/// The gap (#16627). Look along the side edge at the joint vertex `v`: its two faces are two
/// lines through `v` meeting at `pi - a`, `a` the angle between their normals (the angle
/// `check_tangential_edgeuse_at_vertex` compares). Each blend's section centre (a round's ball
/// centre, the corner of a chamfer's two offset planes) stands off its side face by that
/// blend's offset `o` there, so it lies on that face's offset line, at the foot `C_i = v + o
/// n_i` of the vertex's normal. The shared section's centre lies on both offset lines: at
/// their crossing `P`, which stands `o tan(a / 2)` from each foot (the offset lines meet at
/// `pi - a`, and `P`, `C_i` and `v` make a right triangle with its angle `a / 2` at `v`). So
/// the shared section stands at most `|C_1 P| + |P C_2| = 2 o tan(a / 2)` off the blends.
/// MEASURED to match: forced to the Join on rounds and on equal and unequal chamfers at
/// wedges of 60, 90 and 120 degrees, the check's vertex offset was `o a` to eight digits, which
/// `2 o tan(a / 2)` equals to `a^2 / 12` relative (1e-10 here). The offset is a round's radius
/// on any wedge, and a chamfer's `(d' - d cos w) / sin w` off the face with setback `d` (`d'`
/// on the other, wedge angle `w`), not its setback: on a 120 degree wedge setbacks 1 stand
/// `sqrt 3` off, and a bound on the setbacks (or on a round's reach `r cot(w / 2)`, 1 / sqrt 3
/// there) understates the gap. `size` is the largest offset of either surface of either blend.
/// The check holds every vertex strictly within the B-rep's intersection tolerance of each of
/// its faces (`SmVertex::IsWithinXSectTol3dOfFaces`, `gap < XSectTol3d`, twice the B-rep's
/// zone tolerance). So a Join needs `2 size tan(a / 2) < xsect_tol`: `a < 2 atan(xsect_tol /
/// (2 size))`.
///
/// The budget is shrunk for the rounding of the angle `check_tangential_edgeuse_at_vertex`
/// compares: `8 eps` absolute plus `8 eps` relative in the angle between the two normals, and
/// six more roundings in this budget, its quotient by `2 size`, the arctangent and the
/// conversion to degrees and back (`16 eps` relative and `8 eps * size` absolute in all). That
/// margin takes the normals as unit vectors correct to rounding; the error of a face normal
/// evaluated on a curved surface is not bounded here.
///
/// Never above the solvers' tangency tolerance; that tolerance where `size` is not a positive
/// length (no offset for the sections to stand apart by). 0 (no Join at any angle the strict
/// test can pass) where the budget is not a positive length, and for a non-finite size or a
/// tolerance that is not a positive finite length.
#[must_use]
pub fn join_within_xsect_tolerance_deg(size: f64, xsect_tol: f64, tangency_tol_deg: f64) -> f64 {
    if !(size.is_finite() && xsect_tol.is_finite() && xsect_tol > 0.0) {
        return 0.0;
    }
    if size <= EFF_ZERO {
        return tangency_tol_deg;
    }
    let eps = f64::EPSILON;
    let budget = xsect_tol * (1.0 - 16.0 * eps) - 8.0 * eps * size;
    if budget > 0.0 {
        crate::math::rad_to_deg(2.0 * det::atan(budget / (2.0 * size))).min(tangency_tol_deg)
    } else {
        0.0
    }
}

/// The angle (degrees) at which two blends of sizes up to `size` meeting at a vertex are one
/// section within `tol`: their balls' centres stand `size` off the faces, so faces meeting
/// along a side edge at an angle `a` put them `size * a` apart. Capped at `tangency_tol_deg`, the solvers'
/// tangency tolerance; that tolerance where `size` is not a positive length.
#[must_use]
pub fn join_tolerance_deg(size: f64, tol: f64, tangency_tol_deg: f64) -> f64 {
    if size > EFF_ZERO && tol > 0.0 {
        crate::math::rad_to_deg(tol / size).min(tangency_tol_deg)
    } else {
        tangency_tol_deg
    }
}

/// Whether every edge of the corner's ring (`all_eus`) other than the blended ones
/// (`solver_eus`) has faces tangent along it within `tol_deg` (`IsTangentEdge`), and, where it
/// is open, at `vertex` within `join_tol_deg`: there the two balls stand off its two faces.
///
/// # Errors
///
/// [`BlendFailure::EdgeUseWithoutEdge`] for a ring edge use without an edge (status
/// `SM_ERR_NULL_POINTER`); those of the tangency tests.
fn side_edges_tangent(
    k: &Kernel,
    b: &mut Brep,
    vertex: VertexId,
    solver_eus: &[EdgeuseId],
    all_eus: &[EdgeuseId],
    tol_deg: f64,
    join_tol_deg: f64,
) -> Result<bool> {
    let mut blended = Vec::new();
    for &eu in solver_eus {
        blended.push(eu1::edge(b, eu)?);
    }
    for &eu in all_eus {
        let e = eu1::edge(b, eu)?;
        if blended.contains(&e) {
            continue;
        }
        let e = e.ok_or_else(|| edge_use_without_edge(OP_CLASSIFY, eu))?;
        if !edge::is_tangent_edge(k, b, e, tol_deg, false)? {
            return Ok(false);
        }
        if !edge::is_closed(b, e)?
            && !check_tangential_edgeuse_at_vertex(k, b, eu, vertex, join_tol_deg)?
        {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Not upstream (#44221): whether every open side edge of the corner's ring (the edges of
/// `all_eus` other than the blended `solver_eus`) still has its faces tangent within
/// `join_tol_deg` as far from `vertex` as the blends reach down it, `size`. The two blends'
/// rails cross the side edge there, and the balls that end them touch the two faces `size`
/// times the faces' angle apart, as [`join_within_xsect_tolerance_deg`] says of the angle at
/// the vertex. A loft from a rounded outline has side edges whose faces are tangent at the
/// outline and part on the way down: a Join of blends that reach far enough for that to show
/// leaves a gap. A side edge shorter than the reach is not asked: no rail ends on it.
///
/// # Errors
///
/// [`BlendFailure::EdgeUseWithoutEdge`] for a ring edge use without an edge (status
/// `SM_ERR_NULL_POINTER`); those of the evaluations and the tangency test.
pub fn side_edges_tangent_at_reach(
    k: &Kernel,
    b: &mut Brep,
    vertex: VertexId,
    solver_eus: &[EdgeuseId],
    all_eus: &[EdgeuseId],
    size: f64,
    join_tol_deg: f64,
) -> Result<bool> {
    let mut blended = Vec::new();
    for &eu in solver_eus {
        blended.push(eu1::edge(b, eu)?);
    }
    let at = b.vertex(vertex)?.point;
    for &eu in all_eus {
        let e = eu1::edge(b, eu)?;
        if blended.contains(&e) {
            continue;
        }
        let e = e.ok_or_else(|| edge_use_without_edge(OP_CLASSIFY, eu))?;
        if edge::is_closed(b, e)? {
            continue;
        }
        let Some(curve) = edge::curve(b, e)? else {
            continue;
        };
        let ivl = edge::interval(b, e)?;
        let from_start = edge::start_vertex(b, e)? == Some(vertex);
        let (near, far) = if from_start {
            (ivl.min(), ivl.max())
        } else {
            (ivl.max(), ivl.min())
        };
        if curve.evaluate_point(k, far)?.distance(at) < size {
            continue;
        }
        // the point `size` from the vertex, between the two
        let (mut inside, mut outside) = (near, far);
        for _ in 0..REACH_HALVINGS {
            let t = 0.5 * (inside + outside);
            if curve.evaluate_point(k, t)?.distance(at) < size {
                inside = t;
            } else {
                outside = t;
            }
        }
        if !check_tangential_edgeuse_at_parameter(k, b, eu, outside, join_tol_deg)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The halvings that find a side edge's point at a blend's reach: a millionth of the edge.
const REACH_HALVINGS: usize = 20;

/// The fillet solvers [`exact_mitre_curve`] classifies the rounds with
/// (`SmFilletGeom::GetFilletSolver()` of each round's geometry).
pub trait MitreSolvers {
    /// The derived solver of `id`.
    ///
    /// # Errors
    ///
    /// When `id` is not a live solver.
    fn ops(&mut self, id: FilletSolverId) -> Result<&mut dyn FilletSolverOps>;
}

/// The foot of `p` on the plane `plane` (its `point` and unit normal `dir`).
fn foot(p: Point3, plane: &BlendQuadric) -> Point3 {
    p - plane.dir * (p - plane.point).dot(plane.dir)
}

/// One round of [`exact_mitre_curve`] at the rails' crossing X: its fillet geometry, the
/// ball's centre at X, the spine's unit direction and the round's radius.
struct MitreRound {
    geom: FilletGeomId,
    centre: Point3,
    axis: Vec3,
    radius: f64,
}

/// The round of [`exact_mitre_curve`] that the mitre's edge use `eu` spans, at the rails'
/// crossing `x`: a constant circular round on a straight spine (a cylinder) whose offsets
/// meet at X within `tol`. `None` where it is not one.
///
/// # Errors
///
/// [`FilletSetUp::EdgeUseGeom`] where `eu` spans no fillet geometry,
/// [`SolverFailure::FilletGeomWithoutSolver`] where that has no solver,
/// [`FilletSetUp::RailEndVertexUse`] without its vertex use at X,
/// [`FilletSetUp::RailOffsetSurface`] without an offset surface and
/// [`SolverFailure::FilletGeomWithoutCenterLine`] without a centre line (the caller's
/// fillet B-rep, status `SM_ERR_NULL_POINTER`); those of the classification and the
/// evaluations.
fn mitre_round(
    k: &Kernel,
    target: &Brep,
    pseudo: &FilletBrep,
    solvers: &mut dyn MitreSolvers,
    x: VertexId,
    eu: EdgeuseId,
    tol: f64,
) -> Result<Option<MitreRound>> {
    let g = pseudo.fillet_edgeuse(eu)?.fillet_geom().ok_or_else(|| {
        bad_setup(
            OP_EXACT,
            FilletSetUp::EdgeUseGeom,
            Some(EntityRef::Edgeuse(eu)),
        )
    })?;
    let solver_id = pseudo.geom(g)?.fillet_solver().ok_or_else(|| {
        solver_input(
            OP_EXACT,
            SolverFailure::FilletGeomWithoutSolver { fillet_geom: g },
            None,
        )
    })?;
    let vu = pseudo
        .vu_at_rail_end(x, Some(g), None, None)?
        .ok_or_else(|| {
            bad_setup(
                OP_EXACT,
                FilletSetUp::RailEndVertexUse,
                Some(EntityRef::Vertex(x)),
            )
        })?;
    let tsect = pseudo.fillet_vertexuse(vu)?.tsect_pnt().clone();
    let ops = solvers.ops(solver_id)?;
    let blend = classify_exact_blend(&mut *ops, k, target, &tsect)?;
    // Open gap: a round on a circular spine (a torus) has no exact mitre here yet; the
    // mitre is then the rounds' certified SSI curve
    let circular =
        ops.solver().fsg.as_ref().is_some_and(|f| {
            f.fillet_surface_generator_type() == FilletSurfaceGeneratorType::Circular
        });
    if blend.spine != BlendSpine::Line || !circular {
        return Ok(None);
    }
    let solver = ops.solver();
    let mut on = [Point3::default(); 2];
    for ((kk, side), slot) in [SrfIndex::First, SrfIndex::Second]
        .into_iter()
        .enumerate()
        .zip(&mut on)
    {
        let offset = pseudo
            .geom(g)?
            .offset_surface(kk, Some(solver))?
            .ok_or_else(|| bad_setup(OP_EXACT, FilletSetUp::RailOffsetSurface, None))?;
        *slot = offset.surface.evaluate_point(k, tsect.uv_pos(side))?;
    }
    let [on0, on1] = on;
    if on0.distance(on1) > tol {
        return Ok(None);
    }
    let spine = pseudo.geom(g)?.center_line_curve().ok_or_else(|| {
        solver_input(
            OP_EXACT,
            SolverFailure::FilletGeomWithoutCenterLine { fillet_geom: g },
            None,
        )
    })?;
    let Some((_, dir)) = spine.is_line(10, tol)? else {
        return Ok(None);
    };
    let Ok(dir) = dir.unitize() else {
        return Ok(None);
    };
    Ok(Some(MitreRound {
        geom: g,
        centre: on0,
        axis: dir,
        radius: blend.radius,
    }))
}

/// `SmBlendCorner::ExactMitreCurve`: the mitre `mitre` between the rails' crossing X and
/// the side vertex S of `corner` (a Mitre turn) as the rounds' exact plane section, where
/// they are two cylinders of one radius r whose axes meet (at C) and the plane they are
/// symmetric about, through C square to the difference (or sum) of their axes, holds X
/// and S.
///
/// Cylinder 1, axis a through C, is `C + r (cos t u + sin t w) + h a`, u, w square to a.
/// In the plane through C with normal m, `h = -r (cos t u.m + sin t w.m) / a.m`, so its
/// section is `C + r (cos t U + sin t W)`, `U = u - (u.m / a.m) a`, `W = w - (w.m / a.m)
/// a`: the circle's affine image, a rational quadratic arc with the circle arc's weights
/// `(1, cos(t/2), 1)` and its control points mapped. By the symmetry the plane's section of
/// cylinder 2 is the same curve. Its UV curves on the rounds are exact too (rational
/// cubics). Where any of this does not hold the edge is left as it was (the rounds'
/// certified intersection is the mitre then) and `false` is returned.
///
/// Not the fork's: at the Mitre turn that ends on its end face (`end_face_mitre`; four edges at
/// the vertex) the mitre's far end is not S but Q, where the two rounds meet the end face,
/// placed before this. The same conic is then cut at Q: Q must lie on both cylinders and on
/// their plane of symmetry within the corner's tolerance, and it stays where it was placed,
/// on the end face (S, on a side edge, is moved onto the edge's line). The side edge's line
/// and the rounds' other faces are read only for S.
///
/// # Errors
///
/// A [`BlendFailure::FilletSetUpInvalid`] cause where the mitre has no two vertices, no
/// primary edge use or mate, the side vertex is not classified to a side edge use or that
/// has no radial edge use, or the crossing is not classified to a face; those of the rounds
/// (`mitre_round`); [`BlendFailure::FaceHasNoSurface`],
/// [`SolverFailure::EdgeUseWithoutFace`], [`BlendFailure::EdgeUseWithoutEdge`],
/// [`BlendFailure::EdgeWithoutCurve`] and [`SolverFailure::FilletGeomWithoutSurface`] for
/// the body's faces, side edge and the rounds' surfaces (each the caller's input, status
/// `SM_ERR_NULL_POINTER`, the fork's `NER`); those of the evaluations, the classification,
/// the drop and the curve construction.
#[allow(clippy::too_many_lines)] // one fork routine
pub fn exact_mitre_curve(
    k: &Kernel,
    target: &Brep,
    pseudo: &mut FilletBrep,
    corner: &FilletCorner,
    mitre: EdgeId,
    solvers: &mut dyn MitreSolvers,
) -> Result<bool> {
    let no_ends = || {
        bad_setup(
            OP_EXACT,
            FilletSetUp::EdgeVertices,
            Some(EntityRef::Edge(mitre)),
        )
    };
    let start = edge::vertex(pseudo.brep(), mitre)?.ok_or_else(no_ends)?;
    let end = edge::other_vertex(pseudo.brep(), mitre, Some(start))?.ok_or_else(no_ends)?;
    // the mitre that ends on its end face runs to Q, placed on that face
    // ([`end_face_mitre::place_crease_end`]), not to a vertex on a side edge
    let far_placed = corner.end_face_mitre.is_some();
    let far_type = if far_placed {
        FilletVertexType::Precomputed
    } else {
        FilletVertexType::RailXEdgeuse
    };
    let from_s = pseudo.fillet_vertex(start)?.vertex_type == far_type;
    let (s, x) = if from_s { (start, end) } else { (end, start) };
    {
        let sv = pseudo.fillet_vertex(s)?;
        let xv = pseudo.fillet_vertex(x)?;
        if sv.vertex_type != far_type
            || xv.vertex_type != FilletVertexType::RailXRail
            || !sv.is_processed()
            || !xv.is_processed()
        {
            return Ok(false);
        }
    }
    let prim = eu1::primary_edgeuse(pseudo.brep(), mitre)?.ok_or_else(|| {
        bad_setup(
            OP_EXACT,
            FilletSetUp::PrimaryEdgeUse,
            Some(EntityRef::Edge(mitre)),
        )
    })?;
    let mate = eu1::mate(pseudo.brep(), prim)?.ok_or_else(|| {
        bad_setup(
            OP_EXACT,
            FilletSetUp::PrimaryEdgeUseMate,
            Some(EntityRef::Edgeuse(prim)),
        )
    })?;
    let eus = [prim, mate];
    let tol = corner.approx_tol_3d;

    // both rounds constant circular ones on straight spines (cylinders), of one radius; the
    // balls' centres at X and the spines' directions
    let Some(round0) = mitre_round(k, target, pseudo, solvers, x, prim, tol)? else {
        return Ok(false);
    };
    let Some(round1) = mitre_round(k, target, pseudo, solvers, x, mate, tol)? else {
        return Ok(false);
    };
    let geoms = [round0.geom, round1.geom];
    let centre = [round0.centre, round1.centre];
    let axis = [round0.axis, round1.axis];
    // Open gap: two cylinders of unequal radii meet in a quartic, not a plane conic
    let [r0, r1] = [round0.radius, round1.radius];
    let dr = r0;
    if (r1 - dr).abs() > tol || dr <= tol {
        return Ok(false);
    }

    // C: where the axes meet
    let [a0, a1] = axis;
    let [c0, c1] = centre;
    let d = c1 - c0;
    let ab = a0.dot(a1);
    let den = 1.0 - ab * ab;
    if den <= EFF_ZERO {
        return Ok(false); // parallel axes: no turn
    }
    let s1 = (d.dot(a0) - ab * d.dot(a1)) / den;
    let s2 = (ab * d.dot(a0) - d.dot(a1)) / den;
    let c = c0 + a0 * s1;
    let c2 = c1 + a1 * s2;
    if c.distance(c2) > tol {
        return Ok(false);
    }

    // X and the far end exactly. X is the foot of C on the common face. S: on the planes
    // the rounds roll on, where each round's rail on its other face meets the side edge's
    // line. Q (the mitre that ends on its end face): where the two rounds and the end face
    // meet, placed before this.
    let side = if far_placed {
        None
    } else {
        let Some(EntityRef::Edgeuse(side_eu)) =
            pseudo.fillet_vertex(s)?.point_classification().object()
        else {
            return Err(bad_setup(
                OP_EXACT,
                FilletSetUp::PointClassEdgeUse,
                Some(EntityRef::Vertex(s)),
            ));
        };
        let side_radial = eu1::radial(target, side_eu)?.ok_or_else(|| {
            bad_setup(
                OP_EXACT,
                FilletSetUp::RadialEdgeUse,
                Some(EntityRef::Edgeuse(side_eu)),
            )
        })?;
        Some((
            side_eu,
            [
                (side_eu, eu1::face(target, side_eu)?),
                (side_radial, eu1::face(target, side_radial)?),
            ],
        ))
    };
    let Some(EntityRef::Face(common)) = pseudo.fillet_vertex(x)?.point_classification().object()
    else {
        return Err(bad_setup(
            OP_EXACT,
            FilletSetUp::PointClassFace,
            Some(EntityRef::Vertex(x)),
        ));
    };
    let plane_of = |f| -> Result<BlendQuadric> {
        let surface =
            face2::surface(target, f)?.ok_or_else(|| face_without_surface(OP_EXACT, f))?;
        BlendQuadric::from_surface(k, surface, face2::uv_domain(target, f)?.mid(), tol)
    };
    let common_plane = plane_of(common)?;
    let mut wall_planes = [BlendQuadric::default(), BlendQuadric::default()];
    let mut side_line = None;
    if let Some((side_eu, walls)) = side {
        for (slot, (wall_eu, wall)) in wall_planes.iter_mut().zip(walls) {
            let wall = wall.ok_or_else(|| edge_use_without_face(OP_EXACT, wall_eu))?;
            *slot = plane_of(wall)?;
            if slot.kind != QuadricKind::Plane {
                return Ok(false);
            }
        }
        let side_edge =
            eu1::edge(target, side_eu)?.ok_or_else(|| edge_use_without_edge(OP_EXACT, side_eu))?;
        let side_curve = edge::curve(target, side_edge)?
            .ok_or_else(|| edge_without_curve(OP_EXACT, side_edge))?;
        side_line = Some((side_edge, side_curve));
    }
    if common_plane.kind != QuadricKind::Plane {
        return Ok(false);
    }
    let mut edge_line = None;
    if let Some((_, side_curve)) = side_line {
        let Some((edge_pt, edge_dir)) = side_curve.is_line(k, 10, tol)? else {
            return Ok(false);
        };
        let Ok(edge_dir) = edge_dir.unitize() else {
            return Ok(false);
        };
        edge_line = Some((edge_pt, edge_dir));
    }
    let x_pnt = foot(c, &common_plane);
    let (s_pnt, s_pnt1) = if let Some((edge_pt, edge_dir)) = edge_line {
        let mut on_edge = [Point3::default(); 2];
        for ((wall, a), slot) in wall_planes.iter().zip(&axis).zip(&mut on_edge) {
            // the rail on wall ii, Q + s a, meets the edge's line, P + t e
            let q = foot(c, wall);
            let qp = q - edge_pt;
            let ae = a.dot(edge_dir);
            let d2 = 1.0 - ae * ae;
            if d2 <= EFF_ZERO {
                return Ok(false);
            }
            let t = (qp.dot(edge_dir) - ae * qp.dot(*a)) / d2;
            let sp = (ae * qp.dot(edge_dir) - qp.dot(*a)) / d2;
            *slot = edge_pt + edge_dir * t;
            if slot.distance(q + *a * sp) > tol {
                return Ok(false); // the rail misses the edge
            }
        }
        let [s_pnt, s_pnt1] = on_edge;
        (s_pnt, s_pnt1)
    } else {
        // Q is the conic's end only where it lies on both cylinders (and, below, on
        // their plane of symmetry) within the corner's tolerance
        let q_pnt = pseudo.vertex_point(s)?;
        for (ci, ai) in centre.iter().zip(&axis) {
            let off = q_pnt - *ci;
            if ((off - *ai * off.dot(*ai)).length() - dr).abs() > tol {
                return Ok(false);
            }
        }
        (q_pnt, q_pnt)
    };
    if s_pnt1.distance(s_pnt) > tol
        || x_pnt.distance(pseudo.vertex_point(x)?) > tol
        || s_pnt.distance(pseudo.vertex_point(s)?) > tol
    {
        return Ok(false);
    }

    // the plane of symmetry holding X and S
    let mut m = None;
    for sign in [-1.0_f64, 1.0] {
        let Ok(try_m) = (a0 + a1 * sign).unitize() else {
            continue;
        };
        if (x_pnt - c).dot(try_m).abs() <= tol && (s_pnt - c).dot(try_m).abs() <= tol {
            m = Some(try_m);
            break;
        }
    }
    let Some(m) = m else {
        return Ok(false);
    };
    let a = a0;
    let am = a.dot(m);
    if am.abs() <= EFF_ZERO {
        return Ok(false);
    }

    // the arc on cylinder 1 from X (t = 0) to S
    let x_off = x_pnt - c;
    let u = x_off - a * x_off.dot(a);
    if (u.length() - dr).abs() > tol {
        return Ok(false);
    }
    let Ok(u) = u.unitize() else {
        return Ok(false);
    };
    let w = a.cross(u);
    let s_off = s_pnt - c;
    let dt = det::atan2(s_off.dot(w), s_off.dot(u));
    if dt.abs() <= EFF_ZERO || dt.abs() >= 0.99 * core::f64::consts::PI {
        return Ok(false);
    }
    let um = u - a * (u.dot(m) / am);
    let wm = w - a * (w.dot(m) / am);
    // Q is not moved (it is on the end face, and the end ribs start from it): the conic,
    // which ends at Q's angle about the axis, must end at Q within the corner's tolerance
    if far_placed && (c + (um * det::cos(dt) + wm * det::sin(dt)) * dr).distance(s_pnt) > tol {
        return Ok(false);
    }
    // the arc's control points (x, y in U, W) and weights, from X; reversed from S, as the
    // curve runs as the edge does
    let mut arc = [
        (1.0, 0.0, 1.0),
        (1.0, det::tan(0.5 * dt), det::cos(0.5 * dt)),
        (det::cos(dt), det::sin(dt), 1.0),
    ];
    if from_s {
        arc.reverse();
    }
    let mut points = Vec::new();
    let mut weights = Vec::new();
    for (px, py, weight) in arc {
        points.push(c + (um * px + wm * py) * dr);
        weights.push(weight);
    }
    let curve = rational_span(
        3,
        2,
        &points,
        &weights,
        BSplineCurveForm::EllipticArc,
        [0.0, 1.0],
    )?;
    let curve = Curve::from(curve);
    let curve_ivl = curve.natural_interval();

    // Its UV curves on the two rounds, exact: the rational cubic with denominator W(s) (c s
    // + d), read off the round's own parameters at s = 0, 1/2, 1, held where the round's
    // surface at it is the mitre at s = 1/4, 3/4, 1/8, 7/8 (to 1e-12 of the size)
    let ws = arc.map(|(_, _, weight)| weight);
    let size = 1.0 + x_pnt.max_dimension() + dr;
    let mut uvs: [Option<BSplineCurve>; 2] = [None, None];
    for (ii, &g) in geoms.iter().enumerate() {
        let surface = pseudo
            .geom(g)?
            .fillet_surface(None)?
            .ok_or_else(|| {
                solver_input(
                    OP_EXACT,
                    SolverFailure::FilletGeomWithoutSurface { fillet_geom: g },
                    None,
                )
            })?
            .clone();
        // a start for the feet: the round's own (fitted) drop of the mitre
        let domain = surface.natural_uv_domain_with_nurb(k)?;
        let dropped = surface
            .drop_curve::<NoObject>(k, &domain, &curve, &curve_ivl, tol, false, None, true)?;
        let ([drop], false) = (dropped.uv_curves.as_slice(), dropped.max_drop_to_surf > tol) else {
            return Ok(false); // not on that round: its certified intersection
        };
        let at_s = [0.0, 0.5, 1.0, 0.25, 0.75, 0.125, 0.875];
        let mut uv_at = [Point2::default(); 7];
        let mut on = [Point3::default(); 7];
        for (kk, &s_at) in at_s.iter().enumerate() {
            let guess = drop.evaluate_point(k, drop.natural_interval().evaluate(s_at))?;
            let p = curve.evaluate_point(k, curve_ivl.evaluate(s_at))?;
            let Some(found) = foot_on_surface(k, &surface, p, Point2::new(guess.x, guess.y))?
            else {
                return Ok(false);
            };
            if let (Some(uv_slot), Some(on_slot)) = (uv_at.get_mut(kk), on.get_mut(kk)) {
                *uv_slot = found;
                *on_slot = p;
            }
        }
        // which parameter runs along the spine (N / W) and which across it (linear
        // fractional)
        let coord = |kk: usize, dir: usize| -> f64 {
            uv_at
                .get(kk)
                .map_or(0.0, |p| if dir == 0 { p.x } else { p.y })
        };
        let mut exact = None;
        for across in 0..2_usize {
            if exact.is_some() {
                break;
            }
            let p0 = coord(0, across);
            let ph = coord(1, across);
            let p1 = coord(2, across);
            if (ph - p1).abs() <= EFF_ZERO {
                continue;
            }
            let gg = (p1 + p0 - 2.0 * ph) / (ph - p1); // p = (a s + b) / (g s + 1)
            let l = [1.0, 1.0 + gg];
            let num = [p0, p1 * (1.0 + gg)];
            if l[1] <= 0.0 {
                continue;
            }
            let along = 1 - across;
            let u0 = coord(0, along);
            let uh = coord(1, along);
            let u1 = coord(2, along);
            let wh = 0.25 * (ws[0] + 2.0 * ws[1] + ws[2]);
            let n = [
                u0 * ws[0],
                0.5 * (4.0 * uh * wh - u0 * ws[0] - u1 * ws[2]),
                u1 * ws[2],
            ];
            let den = bernstein_product_21(ws, l);
            let along_c = bernstein_product_21(n, l);
            let across_c = bernstein_product_21(ws, num);
            let mut uv_points = Vec::new();
            for ((&dj, &aj), &cj) in den.iter().zip(&along_c).zip(&across_c) {
                let da = aj / dj;
                let dc = cj / dj;
                uv_points.push(if across == 1 {
                    Point3::new(da, dc, 0.0)
                } else {
                    Point3::new(dc, da, 0.0)
                });
            }
            let try_uv = rational_span(
                2,
                3,
                &uv_points,
                &den,
                BSplineCurveForm::Unspecified,
                [curve_ivl.min(), curve_ivl.max()],
            )?;
            let mut holds = true;
            for (&s_at, &want) in at_s.iter().zip(&on) {
                if !holds {
                    break;
                }
                let w_pt = try_uv.evaluate_point(try_uv.natural_interval().evaluate(s_at))?;
                let on_round = surface.evaluate_point(k, Point2::new(w_pt.x, w_pt.y))?;
                holds = on_round.distance(want) <= 1e-12 * size;
            }
            if holds {
                exact = Some(try_uv);
            }
        }
        let Some(exact) = exact else {
            return Ok(false); // the round is not parameterized so: its certified intersection
        };
        if let Some(slot) = uvs.get_mut(ii) {
            *slot = Some(exact);
        }
    }

    set_edge_curve(pseudo.brep_mut(), mitre, Some(curve))?;
    pseudo.set_vertex_point(x, x_pnt)?;
    if let Some((side_edge, side_curve)) = side_line {
        pseudo.set_vertex_point(s, s_pnt)?;
        {
            let ivl = edge::interval(target, side_edge)?;
            let dropped = side_curve.drop_point(
                k,
                &ivl,
                s_pnt,
                None,
                tol,
                None,
                SolverOperation::Minimize,
            )?;
            if dropped.success {
                pseudo
                    .fillet_vertex_mut(s)?
                    .set_original_t_param(dropped.parameter);
            }
        }
    }
    let [uv0, uv1] = uvs;
    for ((eu, g), uv) in eus.into_iter().zip(geoms).zip([uv0, uv1]) {
        pseudo.set_edgeuse_uv_curve(eu, uv.map(Curve::from), true, true)?;
        pseudo.geom_mut(g)?.add_side_fillet_edgeuse(eu);
    }
    pseudo
        .fillet_edge_mut(mitre)?
        .set_fillet_edge_type(FilletEdgeType::Precomputed);
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A classification without a vertex is the caller's input, no vertex given, with the
    /// null-pointer status the bare status had.
    #[test]
    fn a_corner_without_a_vertex_is_no_vertex_given() {
        let mut k = Kernel::default();
        let mut b = crate::primitive::api_primitives::create_box(&mut k, Vec3::ZERO, 1.0, 1.0, 1.0)
            .unwrap();
        let err = classify(&k, &mut b, None, &[], &[], 1.0, 1.0).unwrap_err();
        assert_eq!(err.blend_failure(), Some(&BlendFailure::NoVertexGiven));
        assert_eq!(err.kind(), crate::error::ErrorKind::InvalidInput);
        assert_eq!(
            crate::error::upstream_status(&err),
            Some(SM_ERR_NULL_POINTER)
        );
    }

    /// Two balls of radius 2 stand 2 a apart where their faces meet at an angle a: one within
    /// 4e-5 up to a = 2e-5 rad; never past the solvers' tangency tolerance, which is all there is
    /// without a size.
    #[test]
    fn blends_join_where_their_balls_are_one_within_the_tolerance() {
        let deg = crate::math::rad_to_deg(2e-5);
        assert!((join_tolerance_deg(2.0, 4e-5, 10.0) - deg).abs() <= 1e-15);
        assert_eq!(join_tolerance_deg(1e-9, 4e-5, 2.0), 2.0);
        assert_eq!(join_tolerance_deg(0.0, 4e-5, 10.0), 10.0);
        assert_eq!(join_tolerance_deg(2.0, 0.0, 10.0), 10.0);
    }

    /// #16627: in a B-rep of intersection tolerance 2e-5 blends of size 1 join only below
    /// `2 atan(1e-5)` rad, where `2 tan(a / 2)` reaches 2e-5, less the rounding margin (8 eps
    /// absolute in the angle, 1e-10 of it here), and never at that angle itself. No budget (a size so large that rounding eats it, a tolerance not a
    /// positive finite length, or a non-finite size) admits no Join; no size keeps the tangency
    /// tolerance.
    #[test]
    fn blends_join_only_below_the_intersection_tolerance() {
        let deg = join_within_xsect_tolerance_deg(1.0, 2e-5, 10.0);
        let bound = crate::math::rad_to_deg(2.0 * det::atan(1e-5_f64));
        assert!(deg < bound, "{deg} not below {bound}");
        let a = deg.to_radians();
        assert!(
            2.0 * det::tan(a / 2.0) < 2e-5,
            "{a}: the gap reaches the tolerance"
        );
        assert!(deg > bound * (1.0 - 1e-9), "{deg} far below {bound}");
        assert_eq!(join_within_xsect_tolerance_deg(1e12, 1e-5, 10.0), 0.0);
        assert_eq!(join_within_xsect_tolerance_deg(1.0, 0.0, 10.0), 0.0);
        assert_eq!(join_within_xsect_tolerance_deg(1.0, f64::NAN, 10.0), 0.0);
        assert_eq!(join_within_xsect_tolerance_deg(f64::NAN, 2e-5, 10.0), 0.0);
        assert_eq!(
            join_within_xsect_tolerance_deg(f64::INFINITY, 2e-5, 10.0),
            0.0
        );
        assert_eq!(join_within_xsect_tolerance_deg(0.0, 2e-5, 10.0), 10.0);
        // small blends: capped at the tangency tolerance
        assert_eq!(join_within_xsect_tolerance_deg(1e-9, 2e-5, 2.0), 2.0);
    }

    #[test]
    fn bernstein_product_is_the_cubic() {
        // (1 + t)^2 * (2 - t): Bernstein (1, 2, 4) x (2, 1)
        let p = bernstein_product_21([1.0, 2.0, 4.0], [2.0, 1.0]);
        for t in [0.0, 0.3, 0.5, 1.0_f64] {
            let s = 1.0 - t;
            let cubic = p[0] * s * s * s
                + 3.0 * p[1] * s * s * t
                + 3.0 * p[2] * s * t * t
                + p[3] * t * t * t;
            let want = (s * s + 4.0 * s * t + 4.0 * t * t) * (2.0 * s + t);
            assert!((cubic - want).abs() < 1e-14, "{t}: {cubic} vs {want}");
        }
    }

    #[test]
    fn mitre_turn_needs_three_edges() {
        let turn = BlendCorner {
            event: BlendCornerEvent::Turn,
            turn: BlendTurn::Mitre,
            end: BlendEnd::OnEndFace,
        };
        let e = EdgeuseId::from_index(0);
        assert!(turn.is_mitre_turn(Some(&[e, e, e])));
        assert!(!turn.is_mitre_turn(Some(&[e, e, e, e])));
        assert!(!turn.is_mitre_turn(None));
        let join = BlendCorner {
            event: BlendCornerEvent::Join,
            ..turn
        };
        assert!(!join.is_mitre_turn(Some(&[e, e, e])));
        assert!(!join.is_swept());
    }
}
