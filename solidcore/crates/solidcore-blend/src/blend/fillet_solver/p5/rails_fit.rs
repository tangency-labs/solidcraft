//! `SmFilletSolver::RailsFitTheirFaces` and `LeavesPastAnEnd`: whether every rail of a
//! solver's fillet stays on the face it rolls on.
//!
//! Not upstream (SMLib 1.0.1 has neither): the fork's check, tangency-labs/smlib
//! `fc43974` (refusal), `967f7ab` (`LeavesPastAnEnd`) and `518566f` (a run of off-face
//! intervals is judged once, WR-302, tangency-labs/solidcore#841 and #1024).
//!
//! Deviations: a run of off-face intervals between two stretches on the face is skipped
//! when it both leaves and returns on or beyond the cross section at the same end of the
//! filleted edge (#1580; a run past one end and back past the other, round the far side
//! of a closed rail, is judged, #2175, unless it crosses the face's one side edge that joins
//! both ends both ways and no stretch of it lies in span that the corners do not trim
//! ([`judge_in_span`], SolidCraft #38178): the extension past an end across
//! the short gap to the other end of an edge that runs nearly all round a closed loop lies
//! in the end face between the ends, SolidCraft #19684);
//! `518566f` tries [`leaves_past_an_end`] only for
//! the first and last runs and refuses such a round. Such a run's leave (or return) is
//! also past an end where it crosses the face's side edge at that end heading out past it
//! (or in from beyond it), as for a first or last run ([`past_end_through_side_edge`]): a
//! rail run on round a closed loop of edges comes back onto its face beyond a seam
//! elsewhere on the loop, after its end face has trimmed it. A closed rail of an open edge
//! (#17646) is judged apart from that first, last and interior split, which only follows
//! where the rail's parameter starts: a run across its seam is one run, and a run is judged
//! by its stretches in span, where the edge point nearest the rail is not an end
//! ([`in_span_stretches`]). A run with none lies wholly past the ends, which trim it; a
//! stretch from an end's cross section to the run's crossing of the face's side edge at that
//! end, which [`run_end_past`] puts past it, is the End's there to judge; any other stretch
//! is off the face between the ends, and one from one end's cross section to the other's is
//! a wrap past both ends. A first or last run is also past an
//! end where the filleted edge is closed and the run lies beyond the plane on which the
//! corner at its vertex cuts the rail ([`past_closed_corner`], #2498): the fork takes the
//! top rail of a teardrop's rim, which crosses the rim itself just past the tip, for a
//! cliff overflow. As the fork's `8ba4667` at rev `68fb9162` (WR-631), the check also
//! tells whether a rail rolls over a tangent edge and whether a rail that leaves its
//! face runs on into the body's material ([`RailsFit`], `IsConcaveEdge`,
//! `sm_InsideMaterial`), for the executive's choice between a refusal and a cliff
//! overflow (a convex blend built over a cliff, the material it removes taken from the
//! body: `crate::blend::fillet_cliff_overflow`). The
//! fork's `IsKnifeEdge` ([`is_knife_edge`], `e418750`, WR-665) is here too, used by
//! `SmFilletCorner::Create`. The
//! nearest-edge search of `sm_InsideMaterial` keeps the first of equally near edges, in
//! the face's edge order, as the fork's strict `<` does. There is no recursion.

use super::edge_ride::{edge_ride, ride_beyond};
use super::{RailClassificationContext, LENT_CLASSIFICATION, OP};
use crate::blend::edge_support::outward_normal_near;
use crate::blend::fillet_classification::FilletClassObject;
use crate::blend::fillet_geom::p1::{CornerLookup, FilletBrep, FilletGeomType};
use crate::blend::fillet_geom::p6::rail_end_inside_body;
use crate::blend::fillet_solver::p1::{
    test_manifold_tangent_rollover_at, FilletSolver, FilletSolverOps,
};
use crate::blend::fillet_standard_solver::p1::FilletSurfaceGeneratorType;
use crate::curve::curve::{Curve, CurveKind};
use crate::error::blend::{BlendFailure, CrossingInput, FilletSetUp, SolverFailure};
use crate::error::{EntityRef, Result, SolidError};
use crate::geom::extent1d::Extent1d;
use crate::geom::global_solver::SolverOperation;
use crate::intersect::api_intersectors::curve_plane_parameters;
use crate::intersect::curve_class::p1::CurveClassification;
use crate::intersect::curve_class::p2::ResetOptions;
use crate::intersect::point_class::{PointClassType, PointClassification};
use crate::kernel::Kernel;
use crate::math::BIG_DOUBLE;
use crate::math::{Point3, Vec3, EFF_ZERO};
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::topology::edgeuse::p2 as eu2;
use crate::topology::face::p4 as face_p4;
use crate::topology::{edge, edgeuse::p1 as eu, Brep, EdgeId, FaceId};

/// What [`FilletSolver::rails_fit_their_faces_judged_with_ops`] finds of a solver's rails
/// (the fork's `RailsFitTheirFaces(rbFit, rbRollsOver, rbIntoMaterial)`).
#[derive(Debug, Clone, PartialEq, Eq)]
#[allow(clippy::struct_excessive_bools)] // the fork's out-flags and the same runs' wrap/material judgements
pub struct RailsFit {
    /// `rbFit`: every rail stays on its face (`false` = a rail leaves its face between
    /// the filleted edge's ends, or is nowhere on it).
    pub fit: bool,
    /// `rbRollsOver`: a rail rolls over a tangent edge onto the next face.
    pub rolls_over: bool,
    /// `rbIntoMaterial`: a rail that leaves its face runs on inside the body (judged only
    /// when asked; `false` otherwise).
    pub into_material: bool,
    /// Every judged exit and return is locally concave at its classified parameter.
    /// False when material was not judged or a boundary was not classified.
    pub boundaries_into_material: bool,
    /// Not upstream (#10876): for each run of a rail off its face that makes `fit` false,
    /// the edge it leaves the face across (`None` where it leaves at no classified edge, or
    /// a rail nowhere on its face), in the order found: where the blend overflows, for the
    /// blend corner's Roll-over's second pass to tell an overflow across the cliff at V.
    pub left_across: Vec<Option<EdgeId>>,
    /// The classified return boundary of each judged off-face run between two on-face
    /// stretches. Kept separate so the corner Roll-over retains its exit-only contract.
    pub return_across: Vec<Option<EdgeId>>,
    /// Rail crossings handed to a cliff joined to the next blend span.
    pub continued_cliffs: Vec<(EdgeId, FaceId)>,
    /// Not the fork's (tangency-labs/solidcore#2175): a closed rail leaves its face past
    /// one end of the filleted edge and comes back onto it past the other, round the far
    /// side of the rail. On an open edge only a run off its face across the whole span,
    /// from one end's cross section to the other's, is one (#17646): a run wholly past the
    /// ends is trimmed there, and its face is smaller than the blend between the ends.
    /// On a closed edge the labels instead refer to its periodic seam. Only a certified
    /// concave crash on a closed edge may trim such a run at both boundaries.
    pub wraps_past_both_ends: bool,
    /// Not the fork's (owner 2026-12-06: overflow builds): [`Self::continued_cliffs`] holds
    /// walls a concave blend's run off its face is trimmed by (keep-surface overflow, only
    /// where [`RailClassificationContext::trims_concave_overflow`]).
    pub concave_overflow_trim: bool,
    /// Not the fork's (#32426): a concave round's rail runs off its face across the rim beside
    /// the edge's end wall ([`end_wall_past_rim`]), and was judged as if it did not, because
    /// [`RailClassificationContext::trims_end_rims`] is off.
    pub end_rim_passed: bool,
    /// Not the fork's (tangency-labs/solidcore#3466): whether a crossing in
    /// [`Self::continued_cliffs`] is a cliff join's rim (a corner's [`continued_cliff`]
    /// crossing), not a wall the concave overflow's trim found.
    ///
    /// [`continued_cliff`]: RailClassificationContext::continued_cliff
    pub across_cliff_join: bool,
    /// Not the fork's (#16948): a concave round's run off its face between the edge's ends
    /// that leaves it and comes back onto it across the same sharp convex edge rides that edge
    /// ([`edge_ride`]), taken only where [`RailClassificationContext::rides_edges`] and the
    /// trim of [`Self::concave_overflow_trim`] are on: the ops blend's retry of a blend that took
    /// it and then failed turns both off and gets the refusal it had.
    pub rides_edge: bool,
    /// Not the fork's (#16948): a run that could ride a sharp edge ([`ride_beyond`]) is judged as
    /// off its face, [`RailClassificationContext::rides_edges`] being off. Read off the topology
    /// alone: whether the edge has a pipe the ball can roll on is the ride's own question.
    pub could_ride_edge: bool,
    /// Not upstream (solidcraft#37597): a rail that ends on the edge past its face's side edge
    /// ([`run_on_edges`]) leaves its face and comes back onto it before that: it crosses a gap in
    /// the face, which the round ends at or runs on past
    /// ([`RailClassificationContext::runs_on_past_gaps`]).
    pub crosses_gap: bool,
}

/// `SmFilletSolver::IsKnifeEdge` (the fork's, tangency-labs/smlib `e418750`, WR-665):
/// whether `edge_id` is a knife edge, its two faces tangent along it and folded back on
/// each other, the body's material between them of zero angle (a hole whose wall
/// touches the bottom face along a line). The sector from the edge's primary edge use to
/// its radial at the middle of the edge's interval (`SmEdgeuse::CalcSectorAngle`) is
/// within `tangency_tol_rad` of none or a whole turn (a smooth edge's is a half turn).
/// An edge without primary edge use or radial, or whose sector cannot be computed, is
/// not one.
///
/// # Errors
///
/// [`SolidError::NotFound`] for a dangling id; [`SolidError::Unported`] from the binormal
/// evaluation (any other failure of the sector angle reads as not a knife edge, as the
/// fork's status test does).
pub fn is_knife_edge(
    k: &Kernel,
    target: &mut Brep,
    edge_id: EdgeId,
    tangency_tol_rad: f64,
) -> Result<bool> {
    let Some(primary) = eu::primary_edgeuse(target, edge_id)? else {
        return Ok(false);
    };
    if eu::radial(target, primary)?.is_none() {
        return Ok(false);
    }
    // the sector between the faces, a whole turn or none (a smooth edge's is a half turn)
    let parameter = edge::interval(target, edge_id)?.evaluate(0.5);
    let angle = match crate::topology::edgeuse::p3::calc_sector_angle(k, target, primary, parameter)
    {
        Ok(angle) => angle,
        Err(e)
            if matches!(
                e,
                SolidError::Unported { .. }
                    | SolidError::Cancelled { .. }
                    | SolidError::OutOfFuel { .. }
            ) || e.is_not_certified() =>
        {
            return Err(e);
        }
        Err(_) => return Ok(false),
    };
    // smos_Min
    let other = crate::math::TWO_PI - angle;
    let smaller = if angle < other { angle } else { other };
    Ok(smaller < tangency_tol_rad)
}

/// Not upstream: a scope that reads knife edges by how their faces curve ([`eu2::CuspScope`]),
/// where `edge_id`, an edge to blend, is a concave one: the faces fold back on each other with air
/// between them. `None` for any other edge, and for one that can't be read.
///
/// # Errors
///
/// A cancel, an unported dependency or a preparation request.
pub fn concave_cusp(
    k: &Kernel,
    target: &mut Brep,
    edge_id: EdgeId,
    tangency_tol_rad: f64,
) -> Result<Option<eu2::CuspScope>> {
    let folded = {
        // asked of every edge to blend: a round of an earlier session answers by its net
        let _net = crate::surface::procedural_blend::NetScope::within(k, target.tolerance());
        crate::error::ignored(is_knife_edge(k, target, edge_id, tangency_tol_rad))?
    };
    if folded != Some(true) {
        return Ok(None);
    }
    let scope = eu2::CuspScope::new(k);
    let concave = crate::error::ignored(is_concave_edge(k, target, edge_id))?;
    Ok((concave == Some(true)).then_some(scope))
}

/// `SmFilletSolver::IsConcaveEdge` (fork, WR-631): whether the body's material wedge
/// at `edge` spans more than a half turn (a wall's foot), rather than less (a cliff's
/// rim). The first loop edge use of the edge on the material side (its shell's region
/// not void) is asked `IsConvexRadialSector(10)`. A tangent edge is not concave.
///
/// # Errors
///
/// `SM_ERR` for an edge with no loop edge use on the material side; those of the
/// sector test.
pub fn is_concave_edge(k: &Kernel, target: &mut Brep, edge_id: EdgeId) -> Result<bool> {
    match material_use(target, edge_id)? {
        Some(use_) => eu2::is_convex_radial_sector(k, target, use_, 10, false, 0.0),
        None => Err(SolidError::blend_solver(
            OP,
            SolverFailure::EdgeBoundsNoMaterial { edge: edge_id },
        )),
    }
}

/// The material-side radial-sector test at an actual crossing, rather than the
/// whole-edge samples: a spline seam can change convexity along its length.
fn is_concave_edge_at(
    k: &Kernel,
    target: &mut Brep,
    edge_id: EdgeId,
    parameter: f64,
) -> Result<bool> {
    if !edge::is_manifold(target, edge_id)? {
        return Ok(false);
    }
    let Some(use_) = material_use(target, edge_id)? else {
        return Ok(false);
    };
    let radial = eu::radial(target, use_)?.ok_or_else(|| {
        SolidError::blend_crossing_input_missing(OP, CrossingInput::MaterialEdgeUseRadial)
    })?;
    let options = eu2::StepOffOptions::default();
    let first = eu2::evaluate_binormal_step_off(k, target, use_, parameter, 0.0, &options)?;
    let second = eu2::evaluate_binormal_step_off(k, target, radial, parameter, 0.0, &options)?;
    // The same sign criterion as IsConvexRadialSector at zero angular tolerance,
    // including second-order resolution at knife-edge cusps where one is blended.
    let first_dot = second.face_normal.dot(first.binormal);
    let second_dot = first.face_normal.dot(second.binormal);
    let concave = concave_from_dots(first_dot, second_dot)?;
    if !eu2::CuspScope::open(k) {
        return Ok(concave);
    }
    if let eu2::CuspSector::Decided(cusp_concave) =
        eu2::cusp_sector_is_convex_from_eval(k, target, use_, radial, parameter, &first, &second)?
    {
        return Ok(cusp_concave);
    }
    Ok(concave)
}

/// The sign test of [`is_concave_edge_at`] on its two dot products. A non-finite one is
/// refused, not classified as concave.
///
/// # Errors
///
/// [`BlendFailure::CrossingNotFinite`] for a non-finite dot product.
pub(super) fn concave_from_dots(first_dot: f64, second_dot: f64) -> Result<bool> {
    if !first_dot.is_finite() || !second_dot.is_finite() {
        return Err(SolidError::blend(OP, BlendFailure::CrossingNotFinite));
    }
    Ok(!(first_dot > -EFF_ZERO && second_dot > -EFF_ZERO))
}

/// Whether the edge bounds material: a use of it in a loop of a shell of a region that is
/// not a void (where [`is_concave_edge`] judges it). A sheet's edges bound none.
///
/// # Errors
///
/// Those of the topology queries.
pub fn edge_bounds_material(target: &Brep, edge_id: EdgeId) -> Result<bool> {
    Ok(material_use(target, edge_id)?.is_some())
}

/// [`edge_bounds_material`], but a loop edge use without a shell, or in a shell without a
/// region, is refused rather than taken for "no material" when no use bounds material: a
/// sheet's edges (loop uses in void regions) and a wire edge (no loop uses) bound none, a
/// broken ownership link is a failure. It refuses exactly the edges [`is_concave_edge`] refuses
/// and a sheet does not explain (#19829).
///
/// # Errors
///
/// [`SolverFailure::EdgeBoundsNoMaterial`] (as [`is_concave_edge`]) for an edge with no
/// material use and a loop use without a shell or region; those of the topology queries.
pub fn edge_bounds_material_linked(target: &Brep, edge_id: EdgeId) -> Result<bool> {
    if material_use(target, edge_id)?.is_some() {
        return Ok(true);
    }
    for use_ in edge::edgeuses(target, edge_id, None, None)? {
        if !eu::is_loop_edgeuse(target, use_)? {
            continue;
        }
        let linked = match eu::shell(target, use_)? {
            Some(shell) => crate::topology::shell::shell_region(target, shell)?.is_some(),
            None => false,
        };
        if !linked {
            return Err(SolidError::blend_solver(
                OP,
                SolverFailure::EdgeBoundsNoMaterial { edge: edge_id },
            ));
        }
    }
    Ok(false)
}

/// The first use of the edge in a loop of a shell of a region that is not a void.
fn material_use(target: &Brep, edge_id: EdgeId) -> Result<Option<crate::topology::EdgeuseId>> {
    for use_ in edge::edgeuses(target, edge_id, None, None)? {
        if !eu::is_loop_edgeuse(target, use_)? {
            continue;
        }
        let Some(shell) = eu::shell(target, use_)? else {
            continue;
        };
        let Some(region) = crate::topology::shell::shell_region(target, shell)? else {
            continue;
        };
        // `IsVoid()` as a C++ boolean: any non-zero flag
        if target.region(region)?.is_void() != 0 {
            continue;
        }
        return Ok(Some(use_));
    }
    Ok(None)
}

/// `sm_InsideMaterial` (fork, WR-631): whether a rail that leaves `face` near `point`
/// runs on into the body's material, judged by the face's boundary edge nearest
/// `point` ([`is_concave_edge`]).
///
/// # Errors
///
/// `SM_ERR_NULL_POINTER` when no edge of the face takes the point's drop; those of the
/// drops and of [`is_concave_edge`].
pub fn inside_material(k: &Kernel, target: &mut Brep, face: FaceId, point: Point3) -> Result<bool> {
    let mut nearest = None;
    let mut nearest_dist = BIG_DOUBLE;
    for e in face_p4::edges(target, face, None, false, None)? {
        let Some(curve) = edge::curve(target, e)? else {
            continue;
        };
        let ivl = edge::interval(target, e)?;
        let dropped = curve.drop_point(
            k,
            &ivl,
            point,
            None,
            BIG_DOUBLE,
            None,
            SolverOperation::Minimize,
        )?;
        if dropped.success && dropped.distance < nearest_dist {
            nearest_dist = dropped.distance;
            nearest = Some(e);
        }
    }
    let nearest = nearest
        .ok_or_else(|| SolidError::blend_solver(OP, SolverFailure::PointDropsOnNoFaceEdge))?;
    is_concave_edge(k, target, nearest)
}

/// The first edge of `face`, but for `filleted`, that the straight way `to` (a vector and its
/// length) from the point of `plane` (a point and its unit normal) crosses before its end, and
/// its parameter there; `None` where it crosses none within `tol`. A seam of the face with itself
/// bounds nothing.
///
/// # Errors
/// Those of the lookups and the crossings.
fn first_edge_on_the_way(
    k: &Kernel,
    target: &Brep,
    face: FaceId,
    filleted: EdgeId,
    (from, normal): (Point3, Vec3),
    (to, far): (Vec3, f64),
    tol: f64,
) -> Result<Option<(EdgeId, f64)>> {
    let way = to * (1.0 / far);
    let mut first: Option<(f64, EdgeId, f64)> = None;
    for e in face_p4::edges(target, face, None, false, None)? {
        if e == filleted || !edge::faces(target, e, None)?.iter().any(|&f| f != face) {
            continue;
        }
        // the evaluation copy carries the edge's tolerance, which the crossing of an edge that is
        // not straight reads; the edge's own curve has none recorded
        let Some(curve) = edge::evaluation_curve(target, e)? else {
            continue;
        };
        // an edge that lies in the plane has no crossing of its own
        let crossings = crate::error::ignored(curve_plane_parameters(
            k,
            &curve,
            &edge::interval(target, e)?,
            from,
            normal,
        ))?;
        for t in crossings.unwrap_or_default() {
            let at = curve.evaluate_point(k, t)? - from;
            let run = at.dot(way);
            let on_the_way = run > tol && run < far - tol && (at - way * run).length() <= tol;
            if on_the_way && first.is_none_or(|(least, _, _)| run < least) {
                first = Some((run, e, t));
            }
        }
    }
    Ok(first.map(|(_, e, t)| (e, t)))
}

/// Whether `point` lies behind `face`, on the body's side of its surface, by more than `tol`.
///
/// # Errors
/// Those of the drop and the normal's evaluation.
fn behind_face(k: &Kernel, target: &Brep, face: FaceId, point: Point3, tol: f64) -> Result<bool> {
    let Some(surface) = crate::topology::face::p2::surface(target, face)? else {
        return Ok(false);
    };
    let domain = surface.natural_uv_domain_with_nurb(k)?;
    let dropped =
        surface.drop_point::<NoObject>(k, point, &domain, &DropPointOptions::default())?;
    if !dropped.success {
        return Ok(false);
    }
    let foot = surface.evaluate_point(k, dropped.result_uv)?;
    let Some(outward) = outward_normal_near(k, target, face, point)? else {
        return Ok(false);
    };
    Ok((point - foot).dot(outward) < -tol)
}

/// The edge the solver fillets.
fn filleted_edge(solver: &FilletSolver, target: &Brep) -> Result<EdgeId> {
    let fil_eu = solver.edgeuse(0)?.ok_or_else(|| {
        SolidError::blend_solver(OP, SolverFailure::SolverEdgeUseMissing { index: 0 })
    })?;
    eu::edge(target, fil_eu)?.ok_or_else(|| {
        SolidError::blend_at(
            OP,
            BlendFailure::EdgeUseWithoutEdge,
            EntityRef::Edgeuse(fil_eu),
        )
    })
}

/// The filleted edge's curve.
fn filleted_curve(target: &Brep, fil_edge: EdgeId) -> Result<&Curve> {
    edge::curve(target, fil_edge)?.ok_or_else(|| {
        SolidError::blend_at(
            OP,
            BlendFailure::EdgeWithoutCurve,
            EntityRef::Edge(fil_edge),
        )
    })
}

/// The filleted edge's point and tangent at the start and at the end of its interval, each
/// taken from the edge's own side.
fn end_jets(k: &Kernel, curve: &Curve, ivl: &Extent1d) -> Result<[(Point3, Point3); 2]> {
    let at_start = curve.evaluate(k, ivl.min(), 1, false, true)?;
    let at_end = curve.evaluate(k, ivl.max(), 1, true, true)?;
    let (Some(&p0), Some(&t0), Some(&p1), Some(&t1)) = (
        at_start.first(),
        at_start.get(1),
        at_end.first(),
        at_end.get(1),
    ) else {
        return Err(SolidError::blend_null_defect(OP, JET_SHORT));
    };
    Ok([(p0, t0), (p1, t1)])
}

/// The rail's point and tangent at `rail_param`, from the left or from the right.
fn rail_jet(
    k: &Kernel,
    rail: &Curve,
    rail_param: f64,
    from_left: bool,
) -> Result<(Point3, Point3)> {
    let on_rail = rail.evaluate(k, rail_param, 1, from_left, true)?;
    let (Some(&point), Some(&heading)) = (on_rail.first(), on_rail.get(1)) else {
        return Err(SolidError::blend_null_defect(OP, JET_SHORT));
    };
    Ok((point, heading))
}

/// A curve evaluated with one derivative returned fewer than two values
/// (`SolidError::blend_null_defect`).
const JET_SHORT: &str = "a curve evaluated with one derivative returned fewer than two values: \
                         `Curve::evaluate` returns the point and each derivative asked for";

/// Whether the run off the support leaves through the rim of the cliff (a plane, or an
/// analytic cylinder or cone continued as itself) of a neighboring span, on the cliff's
/// outward side. The joined corner does
/// not cut off that interval: the cliff trims the full continuous blend.
fn continued_cliff_crossing(
    solver: &FilletSolver,
    k: &Kernel,
    target: &Brep,
    context: &impl RailClassificationContext,
    rail: &Curve,
    at: &PointClassification<FilletClassObject>,
    outside_param: f64,
) -> Result<Option<(EdgeId, FaceId)>> {
    let (PointClassType::Edge, Some(object)) = (at.point_class(), at.object()) else {
        return Ok(None);
    };
    let EntityRef::Edge(rim) = object.target_entity()? else {
        return Ok(None);
    };
    let source = filleted_edge(solver, target)?;
    let (first, last) = edge::start_end_vertices(target, source)?;
    for end in [first, last].into_iter().flatten() {
        let Some(wall) = context.continued_cliff(end, rim) else {
            continue;
        };
        let Some(cliff) = crate::blend::fillet_overflow::ContinuedWall::of(k, target, wall)? else {
            continue;
        };
        let point = rail.evaluate_point(k, outside_param)?;
        if cliff.signed_outward_distance(point) > solver.approx_tol_3d {
            return Ok(Some((rim, wall)));
        }
    }
    Ok(None)
}

/// A flat split is neither concave nor convex. Require the sector on the
/// void side to pass the same strict test used on the material side for
/// concavity, so a coplanar neighbour cannot cap the round.
pub(super) fn convex_end_side(k: &Kernel, target: &mut Brep, side: EdgeId) -> Result<bool> {
    let Some(inside) = material_use(target, side)? else {
        return Ok(false);
    };
    let Some(outside) = eu::mate(target, inside)? else {
        return Ok(false);
    };
    eu2::is_convex_radial_sector(k, target, outside, 10, false, 0.0)
}

/// At an open end a round can cross the rim just before the side edge it
/// would normally end on (#32426). The two walls together close the trim:
/// the crossed rim clips the round and the short side caps it. Require that
/// exact sequence in the support loop and a unique convex planar corner.
fn end_wall_past_rim(
    k: &Kernel,
    target: &mut Brep,
    face: FaceId,
    source: EdgeId,
    rim: EdgeId,
) -> Result<Option<(EdgeId, FaceId)>> {
    use crate::blend::fillet_overflow::ContinuedWall;
    let mut found = None;
    for use_ in edge::edgeuses(target, source, None, None)? {
        if eu::face(target, use_)? != Some(face) || !eu::is_loop_edgeuse(target, use_)? {
            continue;
        }
        for step in [eu::cw_edgeuse, eu::ccw_edgeuse] {
            let Some(next) = step(target, use_)? else {
                continue;
            };
            let Some(after) = step(target, next)? else {
                continue;
            };
            if eu::edge(target, after)? != Some(rim) {
                continue;
            }
            let Some(side) = eu::edge(target, next)? else {
                continue;
            };
            // The two orientations of the same loop visit the same side.
            if found.is_some_and(|(previous, _)| previous == side) {
                continue;
            }
            if found.is_some()
                || side == source
                || side == rim
                || !edge::is_manifold(target, side)?
                || !convex_end_side(k, target, side)?
            {
                return Ok(None);
            }
            let faces = edge::faces(target, side, None)?;
            let wall = match faces.as_slice() {
                [a, b] if *a == face && *b != face => *b,
                [a, b] if *b == face && *a != face => *a,
                _ => return Ok(None),
            };
            if !matches!(
                ContinuedWall::of(k, target, wall)?,
                Some(ContinuedWall::Plane { .. })
            ) {
                return Ok(None);
            }
            found = Some((side, wall));
        }
    }
    Ok(found)
}

/// The walls a concave blend's run off its face is trimmed by (not the fork's): where the
/// blend adds material (its edge is concave) and the run leaves `face` and comes back onto
/// it (`ends`) across edges (rims) that are convex there, each rim's other face (its wall)
/// is planar or an analytic cylinder or cone that continues as itself, and the run's point at
/// `outside_param` lies past one of the walls' surfaces: each rim with its wall. `None`
/// otherwise. When `cap_end_wall` is set, an open round leaving across one planar rim beside
/// its end wall also collects that end wall ([`end_wall_past_rim`]).
fn concave_blend_walls_past(
    solver: &FilletSolver,
    k: &Kernel,
    target: &mut Brep,
    face: FaceId,
    rail: &Curve,
    ends: &[&PointClassification<FilletClassObject>],
    outside_param: f64,
    cap_end_wall: bool,
) -> Result<Option<Vec<(EdgeId, FaceId)>>> {
    let fil_edge = filleted_edge(solver, target)?;
    if !is_concave_edge(k, target, fil_edge)? {
        return Ok(None);
    }
    let point = rail.evaluate_point(k, outside_param)?;
    let mut walls: Vec<(EdgeId, FaceId)> = Vec::new();
    let mut past = false;
    for at in ends {
        let rim = match (at.point_class(), at.object()) {
            (PointClassType::Edge, Some(object)) => match object.target_entity()? {
                EntityRef::Edge(edge) => edge,
                _ => return Ok(None),
            },
            _ => return Ok(None),
        };
        if rim == fil_edge || is_concave_edge_at(k, target, rim, at.t_param())? {
            return Ok(None);
        }
        let faces = edge::faces(target, rim, None)?;
        let wall = match faces.as_slice() {
            [a, b] if *a == face => *b,
            [a, b] if *b == face => *a,
            _ => return Ok(None),
        };
        let Some(cliff) = crate::blend::fillet_overflow::ContinuedWall::of(k, target, wall)? else {
            return Ok(None);
        };
        if cap_end_wall {
            if !matches!(
                cliff,
                crate::blend::fillet_overflow::ContinuedWall::Plane { .. }
            ) || !solver.fsg.as_ref().is_some_and(|g| {
                g.fillet_surface_generator_type() == FilletSurfaceGeneratorType::Circular
            }) {
                return Ok(None);
            }
            // The end plane clips the whole sheet. A curved rail could
            // cross it earlier, cutting off a valid part of the round.
            let straight = |c: &Curve| -> Result<bool> {
                Ok(match c.kind() {
                    CurveKind::Line(_) => true,
                    CurveKind::BSpline(_) => c.number_control_points()? == 2,
                    _ => false,
                })
            };
            if !straight(rail)? || !straight(filleted_curve(target, fil_edge)?)? {
                return Ok(None);
            }
            let Some(cap) = end_wall_past_rim(k, target, face, fil_edge, rim)? else {
                return Ok(None);
            };
            walls.push(cap);
        }
        past |= cliff.signed_outward_distance(point) > solver.approx_tol_3d;
        if !walls.contains(&(rim, wall)) {
            walls.push((rim, wall));
        }
    }
    Ok(past.then_some(walls))
}

/// The walls a concave chamfer's rail that is nowhere on its face is trimmed by (not the
/// fork's, #24779): where the chamfer adds material (its edge is concave) and every other edge
/// of `face` is a rim, convex and between `face` and one other face (its wall), each rim with
/// its wall. The face is narrower than the blend everywhere (a slot's floor beside the wall
/// it is chamfered to, its far side the body's outline): the blend fills the void over the
/// whole of it, and each wall, continued into the void, trims it there, as
/// [`concave_blend_walls_past`] trims a run that leaves the face and comes back. A wall may be
/// curved. `None` otherwise: a round, a face with another concave edge, or an edge of it that
/// is not between two faces, and every chamfer that takes material off.
fn concave_blend_rims_of_face(
    solver: &FilletSolver,
    k: &Kernel,
    target: &mut Brep,
    face: FaceId,
) -> Result<Option<Vec<(EdgeId, FaceId)>>> {
    // a chamfer's: a round's ball over the consumed face is not this construction
    let chamfer = solver
        .fsg
        .as_ref()
        .is_some_and(|g| g.fillet_surface_generator_type() == FilletSurfaceGeneratorType::Linear);
    if !chamfer {
        return Ok(None);
    }
    let fil_edge = filleted_edge(solver, target)?;
    if !is_concave_edge(k, target, fil_edge)? {
        return Ok(None);
    }
    let mut walls: Vec<(EdgeId, FaceId)> = Vec::new();
    for rim in face_p4::edges(target, face, None, false, None)? {
        if rim == fil_edge {
            continue;
        }
        if !edge::is_manifold(target, rim)? || is_concave_edge(k, target, rim)? {
            return Ok(None);
        }
        let faces = edge::faces(target, rim, None)?;
        let wall = match faces.as_slice() {
            [a, b] if *a == face && *b != face => *b,
            [a, b] if *b == face && *a != face => *a,
            _ => return Ok(None),
        };
        if !walls.contains(&(rim, wall)) {
            walls.push((rim, wall));
        }
    }
    Ok((!walls.is_empty()).then_some(walls))
}

/// The walls a concave round's rail that is nowhere on its face is trimmed by where it only
/// touches the face's rim at an end of the filleted edge (not the fork's, #41681):
/// each rim the rail's point beside an end of the edge lies on, convex and between `face` and a
/// wall that continues as itself ([`ContinuedWall::of`]), with that wall, where the rail's point
/// beside the edge's middle lies past the wall. A round as wide as the floor in front of a
/// pocket's wall touches the floor's far edge all along the wall's straight part, and past it
/// runs beyond that edge round the arc the wall ends in: the run off the face that
/// [`concave_blend_walls_past`] trims, with nothing left of the rail on the face. `None`
/// otherwise, for a chamfer and for a blend that takes material off.
///
/// [`ContinuedWall::of`]: crate::blend::fillet_overflow::ContinuedWall::of
fn concave_round_rims_touched(
    solver: &FilletSolver,
    k: &Kernel,
    target: &mut Brep,
    face: FaceId,
    rail: &Curve,
) -> Result<Option<Vec<(EdgeId, FaceId)>>> {
    let chamfer = solver
        .fsg
        .as_ref()
        .is_some_and(|g| g.fillet_surface_generator_type() == FilletSurfaceGeneratorType::Linear);
    let fil_edge = filleted_edge(solver, target)?;
    if chamfer || !is_concave_edge(k, target, fil_edge)? {
        return Ok(None);
    }
    // the points of the rail nearest the edge's ends and middle
    let ivl = edge::interval(target, fil_edge)?;
    let fil_curve = filleted_curve(target, fil_edge)?;
    let mut beside = [Point3::default(); 3];
    for (point, at) in beside.iter_mut().zip([0.0, 1.0, 0.5]) {
        let from = fil_curve.evaluate_point(k, ivl.evaluate(at))?;
        let Some(on_rail) = foot_on(k, rail, &rail.natural_interval(), from)? else {
            return Ok(None);
        };
        *point = on_rail;
    }
    let [start, end, middle] = beside;
    let mut walls = Vec::new();
    let mut past = false;
    for rim in face_p4::edges(target, face, None, false, None)? {
        if rim == fil_edge || !edge::is_manifold(target, rim)? {
            continue;
        }
        let touched = match edge::curve(target, rim)? {
            Some(curve) => {
                let ivl = edge::interval(target, rim)?;
                let mut touched = false;
                for at in [start, end] {
                    touched |= foot_on(k, curve, &ivl, at)?
                        .is_some_and(|foot| (foot - at).length() <= solver.approx_tol_3d);
                }
                touched
            }
            None => false,
        };
        if !touched || is_concave_edge(k, target, rim)? {
            continue;
        }
        let faces = edge::faces(target, rim, None)?;
        let wall = match faces.as_slice() {
            [a, b] if *a == face && *b != face => *b,
            [a, b] if *b == face && *a != face => *a,
            _ => return Ok(None),
        };
        let Some(cliff) = crate::blend::fillet_overflow::ContinuedWall::of(k, target, wall)? else {
            return Ok(None);
        };
        past |= cliff.signed_outward_distance(middle) > solver.approx_tol_3d;
        walls.push((rim, wall));
    }
    Ok(past.then_some(walls))
}

/// The point of `curve` within `ivl` nearest `from`; `None` where it is not found.
///
/// # Errors
///
/// Those of the drop and the evaluation.
fn foot_on(k: &Kernel, curve: &Curve, ivl: &Extent1d, from: Point3) -> Result<Option<Point3>> {
    let dropped = curve.drop_point(
        k,
        ivl,
        from,
        None,
        BIG_DOUBLE,
        None,
        SolverOperation::Minimize,
    )?;
    if !dropped.success {
        return Ok(None);
    }
    curve.evaluate_point(k, dropped.parameter).map(Some)
}

/// `SmFilletSolver::LeavesPastAnEnd`: whether a rail that leaves the face it rolls on at
/// `leave` (rail parameter `rail_param`) does so past an end of the filleted edge, where
/// the corner at that end trims it; otherwise it leaves the face beside the edge.
///
/// At an end the fillet stops in one of two ways, and its rail leaves the face only after
/// it: the face ends there in its side edge (the edge before or after the filleted edge
/// in the face's loop), and the rail leaves across that side edge or through one of its
/// vertices; or the face goes on past the end, and the rail stays on it to the end's cross
/// section and beyond (the edge point nearest where it leaves is an end).
fn leaves_past_an_end(
    solver: &FilletSolver,
    k: &Kernel,
    target: &Brep,
    face: FaceId,
    rail: &Curve,
    rail_param: f64,
    leave: &PointClassification<FilletClassObject>,
    run_on: &[RunOnEdge],
    inside_body: [bool; 2],
) -> Result<bool> {
    let fil_edge = filleted_edge(solver, target)?;
    // `NER(pEdgeCurve)` before either test
    filleted_curve(target, fil_edge)?;

    // Across or through the face's side edge at an end.
    if !side_edge_ends(target, fil_edge, face, leave, run_on)?.is_empty() {
        return Ok(true);
    }

    // On or beyond the cross section at an end, where the corner there trims the rail; not where
    // the rail runs on inside the body from here to that corner's own end of it
    Ok(beyond_end_section(solver, k, target, rail, rail_param)?
        .is_some_and(|end| inside_body.get(end) != Some(&true)))
}

/// Not upstream (SolidCraft #39694): for each end of the filleted edge (0 its start vertex, 1 its
/// end vertex) whether the End there ends `rail` inside the body, on its side edge's line carried
/// on into a wall ([`rail_end_inside_body`]). The rail leaves its face at that wall's foot, which
/// can lie past the end's cross section where the side edge is not square to the filleted edge:
/// the corner does not trim it there, the wall does.
///
/// # Errors
/// Those of the topology and corner lookups and of the test.
fn ends_inside_body(
    k: &Kernel,
    target: &mut Brep,
    fillets: &FilletBrep,
    corners: CornerLookup<'_>,
    fil_edge: EdgeId,
    rail: EdgeId,
) -> Result<[bool; 2]> {
    let (fil_start, fil_end) = edge::start_end_vertices(target, fil_edge)?;
    let mut found = [false; 2];
    if fil_start == fil_end {
        return Ok(found);
    }
    let (start, end) = edge::start_end_vertices(fillets.brep(), rail)?;
    for rail_end in [start, end].into_iter().flatten() {
        let Some(corner) = fillets.fillet_vertex(rail_end)?.fillet_corner() else {
            continue;
        };
        let corner = corners.corner(corner)?;
        let Some(at) = corner.filleted_vertex() else {
            continue;
        };
        for (slot, vertex) in found.iter_mut().zip([fil_start, fil_end]) {
            if vertex == Some(at) && !*slot {
                *slot = rail_end_inside_body(k, target, fillets, corner, rail_end)?;
            }
        }
    }
    Ok(found)
}

/// The edge of the rail's face on which the End at an end of the filleted edge found the rail's
/// end past the face's side edge there ([`run_on_edges`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct RunOnEdge {
    edge: EdgeId,
    /// The end of the filleted edge the End is at: 0 its start vertex, 1 its end vertex.
    end: usize,
}

/// The edges past the face's side edges on which the Ends at the filleted edge's ends found the
/// ends of `rail`: where the end face runs on smoothly past the side edge's far end into the next
/// face, a rail that runs past that end ends on its face's edge with that next face
/// (`FilletVertex::end_face_run_on`, which the rail's search records). None for a rail that ends
/// on its side edge, or past it another way: across a rolled-over edge the rail is still to be
/// judged as rolling over it.
///
/// # Errors
/// Those of the topology and corner lookups.
fn run_on_edges(
    target: &Brep,
    fillets: &FilletBrep,
    corners: CornerLookup<'_>,
    fil_edge: EdgeId,
    rail: EdgeId,
) -> Result<Vec<RunOnEdge>> {
    let (fil_start, fil_end) = edge::start_end_vertices(target, fil_edge)?;
    let (start, end) = edge::start_end_vertices(fillets.brep(), rail)?;
    let mut found = Vec::new();
    for rail_end in [start, end].into_iter().flatten() {
        let record = fillets.fillet_vertex(rail_end)?;
        let (true, Some(on), Some(corner)) = (
            record.is_processed(),
            record.end_face_run_on(),
            record.fillet_corner(),
        ) else {
            continue;
        };
        // a rail's end solved again elsewhere since is not on that edge
        if record.point_class_object() != Some(EntityRef::Edgeuse(on)) {
            continue;
        }
        let (Some(edge), Some(at)) = (
            eu::edge(target, on)?,
            corners.corner(corner)?.filleted_vertex(),
        ) else {
            continue;
        };
        for (end, vertex) in [fil_start, fil_end].into_iter().enumerate() {
            if vertex == Some(at) {
                found.push(RunOnEdge { edge, end });
            }
        }
    }
    Ok(found)
}

/// The edges of `rolled`, the face a rail rolled onto from its own face `own`, that carry the
/// side edges at the ends of `fil_edge` on (#17221): the side edge of `own` at an end lies on a
/// face there, and where that face goes on beside `rolled` too, their edge starts where the side
/// edge stops. The End on that face trims the rolled rail there, as it trims a rail that stays
/// on `own` at the side edge itself.
///
/// # Errors
/// Those of the topology lookups.
fn rolled_side_edges(
    target: &Brep,
    fil_edge: EdgeId,
    own: FaceId,
    rolled: FaceId,
) -> Result<Vec<RunOnEdge>> {
    let beside = edge::faces(target, fil_edge, None)?;
    let (fil_start, fil_end) = edge::start_end_vertices(target, fil_edge)?;
    let mut found = Vec::new();
    for (end, vertex) in [fil_start, fil_end].into_iter().enumerate() {
        let Some(vertex) = vertex else {
            continue;
        };
        for side in crate::topology::vertex::edges(target, vertex, None)? {
            let faces = edge::faces(target, side, None)?;
            let Some(&end_face) = faces.iter().find(|f| !beside.contains(f) && **f != rolled)
            else {
                continue;
            };
            if side == fil_edge || !faces.contains(&own) {
                continue;
            }
            let (first, second) = edge::start_end_vertices(target, side)?;
            let far = if first == Some(vertex) { second } else { first };
            let Some(far) = far else {
                continue;
            };
            for edge in crate::topology::vertex::edges(target, far, None)? {
                let faces = edge::faces(target, edge, None)?;
                if faces.contains(&rolled) && faces.contains(&end_face) {
                    found.push(RunOnEdge { edge, end });
                }
            }
        }
    }
    Ok(found)
}

/// The ends of the filleted edge (0 its start vertex, 1 its end vertex) whose side edge in
/// `face`'s loop (the edge before or after the filleted edge there) the rail crosses at
/// `at`, across it or through one of its vertices: none where `at` is on no side edge, both
/// where the side edge joins them (a loop of two edges).
///
/// Where the End at an end found the rail's end past its side edge, on the edge across which the
/// end face runs on (`run_on`, [`run_on_edges`]), that edge is the end's as its side edge is: the
/// End trims the rail there. It can dip below the end's cross section, so that the rail leaves
/// its face there before that section, beside the filleted edge: that is no cliff.
fn side_edge_ends(
    target: &Brep,
    fil_edge: EdgeId,
    face: FaceId,
    at: &PointClassification<FilletClassObject>,
    run_on: &[RunOnEdge],
) -> Result<Vec<usize>> {
    let (fil_start, fil_end) = edge::start_end_vertices(target, fil_edge)?;
    let (leave_edge, leave_vertex) = match (at.point_class(), at.object()) {
        (PointClassType::Edge, Some(o)) => match o.target_entity()? {
            EntityRef::Edge(e) => (Some(e), None),
            _ => (None, None),
        },
        (PointClassType::Vertex, Some(o)) => match o.target_entity()? {
            EntityRef::Vertex(v) => (None, Some(v)),
            _ => (None, None),
        },
        _ => (None, None),
    };
    for use_ in edge::edgeuses(target, fil_edge, None, None)? {
        if eu::face(target, use_)? != Some(face) || !eu::is_loop_edgeuse(target, use_)? {
            continue;
        }
        for next in [
            eu::cw_edgeuse(target, use_)?,
            eu::ccw_edgeuse(target, use_)?,
        ] {
            let Some(side) = next.map(|n| eu::edge(target, n)).transpose()?.flatten() else {
                continue;
            };
            if side == fil_edge {
                continue;
            }
            let (first, second) = edge::start_end_vertices(target, side)?;
            let crosses = leave_edge == Some(side)
                || leave_vertex.is_some_and(|v| first == Some(v) || second == Some(v));
            if !crosses {
                continue;
            }
            return Ok([fil_start, fil_end]
                .into_iter()
                .enumerate()
                .filter(|(_, v)| v.is_some() && (*v == first || *v == second))
                .map(|(end, _)| end)
                .collect());
        }
    }
    let mut ends = Vec::new();
    for &RunOnEdge { edge, end } in run_on {
        let (first, second) = edge::start_end_vertices(target, edge)?;
        let crosses = leave_edge == Some(edge)
            || leave_vertex.is_some_and(|v| first == Some(v) || second == Some(v));
        if crosses && !ends.contains(&end) {
            ends.push(end);
        }
    }
    Ok(ends)
}

/// The end of the filleted edge past which a rail crosses its face's side edge at that end
/// (at rail parameter `rail_param`, classified `at`), if it does: `leaving` the face, heading
/// out past the end; else coming back onto it, heading in from beyond the end. On a loop of
/// two edges, where the side edge joins both ends, the crossing is at the end nearer it.
///
/// A rail that crosses its face's side edge at an end has reached the boundary the corner at
/// that end owns, and the End there judges what lies past the crossing: an End on the end
/// face trims the blend there, a tangent end builds its end curve from the crossing, and an
/// End at a smooth vertex judges the rail on to its end on the cap plane. A rail run on round a
/// closed loop of edges can come back onto its face beyond a seam elsewhere on the loop,
/// and a closed rail's run is judged wherever its parameter starts (#17646), so the run off
/// the face across the side edge need not be a first or last one; and where the end face
/// slopes back over the face, the crossing lies before the end's cross section, so the
/// cross section test alone takes it for a rail leaving beside the edge.
#[allow(clippy::too_many_arguments)] // the run's crossing, as `leaves_past_an_end` takes it
fn past_end_through_side_edge(
    k: &Kernel,
    target: &Brep,
    fil_edge: EdgeId,
    face: FaceId,
    rail: &Curve,
    rail_param: f64,
    at: &PointClassification<FilletClassObject>,
    leaving: bool,
    run_on: &[RunOnEdge],
) -> Result<Option<usize>> {
    let ends = side_edge_ends(target, fil_edge, face, at, run_on)?;
    if ends.is_empty() {
        return Ok(None);
    }
    let curve = filleted_curve(target, fil_edge)?;
    let jets = end_jets(k, curve, &edge::interval(target, fil_edge)?)?;
    // the side it leaves toward, or comes from
    let (point, heading) = rail_jet(k, rail, rail_param, leaving)?;
    Ok(crossing_end(&ends, jets, point, heading, leaving))
}

/// Of the ends `ends` (0 the start, 1 the end) of a filleted edge whose point and tangent
/// there are `jets`, the one a rail crossing a side edge at `point`, heading `heading`, is
/// past: `leaving` its face heading out past that end, else coming back heading in from
/// beyond it. Where the side edge joins both ends (a loop of two edges), the crossing is at
/// the nearer one, and only that end is judged.
pub(super) fn crossing_end(
    ends: &[usize],
    jets: [(Point3, Point3); 2],
    point: Point3,
    heading: Point3,
    leaving: bool,
) -> Option<usize> {
    let [(start, start_tangent), (end, end_tangent)] = jets;
    let nearer = if ends.len() > 1 {
        usize::from(point.distance(end) < point.distance(start))
    } else {
        *ends.first()?
    };
    // the edge's tangent at that end, pointing out past it
    let ahead = if nearer == 0 {
        -heading.dot(start_tangent)
    } else {
        heading.dot(end_tangent)
    };
    ((leaving && ahead > 0.0) || (!leaving && ahead < 0.0)).then_some(nearer)
}

/// The end of the filleted edge a run of a rail off its face between two stretches on it
/// lies past, through the face's side edge at that end ([`past_end_through_side_edge`]) or
/// on or beyond the end's cross section ([`beyond_end_section`]): `leaving` at the run's
/// first point, else coming back at its last.
#[allow(clippy::too_many_arguments)] // the run's crossing, as `leaves_past_an_end` takes it
fn run_end_past(
    solver: &FilletSolver,
    k: &Kernel,
    target: &Brep,
    face: FaceId,
    rail: &Curve,
    rail_param: f64,
    at: &PointClassification<FilletClassObject>,
    leaving: bool,
    run_on: &[RunOnEdge],
) -> Result<Option<usize>> {
    let fil_edge = filleted_edge(solver, target)?;
    match past_end_through_side_edge(
        k, target, fil_edge, face, rail, rail_param, at, leaving, run_on,
    )? {
        Some(end) => Ok(Some(end)),
        None => beyond_end_section(solver, k, target, rail, rail_param),
    }
}

/// Whether a first or last run of a rail off its face (`entering`: the first, which comes
/// onto the face at `rail_param`; else the last, which leaves it there) lies past the
/// corner where a closed filleted edge meets itself (not the fork's, tangency-labs/solidcore#2498).
///
/// Both ends of a closed edge are its one vertex V, and the corner there cuts each end's
/// blend where it meets the other's, on the plane through V bisecting the edge's end
/// tangents T0 (at its start) and T1 (at its end), of normal T0 + T1: the start's blend on
/// its positive side, the end's on its negative side (for a G1 closure, the cross section
/// at V). A rail runs from beyond that plane into its own blend's side, so a run lies past
/// the corner when the rail, where it comes onto the face, is still to cross the plane
/// ahead of it (or, where it leaves, has crossed it behind it). A rail of one end's blend
/// that reaches the other end's stretch of the edge before the plane (a convex corner at
/// V of interior angle a, the rail meeting the edge's other stretch r / sin a from V) leaves
/// the face across the filleted edge itself, which `LeavesPastAnEnd` takes for a rail
/// beside the edge: its face's loop has no side edge at V, and the edge point nearest
/// where it leaves is that point of the edge, not an end.
fn past_closed_corner(
    solver: &FilletSolver,
    k: &Kernel,
    target: &Brep,
    rail: &Curve,
    rail_param: f64,
    entering: bool,
) -> Result<bool> {
    let fil_edge = filleted_edge(solver, target)?;
    if edge::start_vertex(target, fil_edge)? != edge::end_vertex(target, fil_edge)? {
        return Ok(false);
    }
    let curve = filleted_curve(target, fil_edge)?;
    let [(vertex, t0), (_, t1)] = end_jets(k, curve, &edge::interval(target, fil_edge)?)?;
    let normal = t0.unitize()? + t1.unitize()?;
    let (point, heading) = rail_jet(k, rail, rail_param, !entering)?;
    let side = (point - vertex).dot(normal);
    let ahead = heading.dot(normal);
    Ok(if entering {
        side * ahead < 0.0
    } else {
        side * ahead > 0.0
    })
}

/// The second test of `SmFilletSolver::LeavesPastAnEnd`: the end of the filleted edge (0
/// its interval's start, 1 its end) on or beyond whose cross section the rail's point at
/// `rail_param` lies (the edge point nearest it is that end, within the solver's 3D
/// tolerance), if any.
fn beyond_end_section(
    solver: &FilletSolver,
    k: &Kernel,
    target: &Brep,
    rail: &Curve,
    rail_param: f64,
) -> Result<Option<usize>> {
    let fil_edge = filleted_edge(solver, target)?;
    let edge_curve = filleted_curve(target, fil_edge)?;
    let ivl = edge::interval(target, fil_edge)?;
    let leave_point = rail.evaluate_point(k, rail_param)?;
    let dropped = edge_curve.drop_point(
        k,
        &ivl,
        leave_point,
        None,
        BIG_DOUBLE,
        None,
        SolverOperation::Minimize,
    )?;
    if !dropped.success {
        return Err(SolidError::blend_solver(
            OP,
            SolverFailure::LeavePointDoesNotDropOnEdge,
        ));
    }
    let foot = edge_curve.evaluate_point(k, dropped.parameter)?;
    // Not the fork's (#16654): the drop may stop at the far end of the edge, a local minimum
    // (a point past the end of an arc of more than a half turn is nearest that end, yet moving
    // in from the other end first takes it further away): an end nearer the point than the
    // foot found is the nearest point of the edge.
    let reach = foot.distance(leave_point);
    let mut nearest: Option<(usize, f64)> = None;
    for (index, end) in [ivl.min(), ivl.max()].into_iter().enumerate() {
        let away = edge_curve.evaluate_point(k, end)?.distance(leave_point);
        if away < reach - solver.approx_tol_3d && nearest.is_none_or(|(_, d)| away < d) {
            nearest = Some((index, away));
        }
    }
    if let Some((index, _)) = nearest {
        return Ok(Some(index));
    }
    for (index, end) in [ivl.min(), ivl.max()].into_iter().enumerate() {
        if foot.distance(edge_curve.evaluate_point(k, end)?) <= solver.approx_tol_3d {
            return Ok(Some(index));
        }
    }
    Ok(None)
}

/// The curve and interval of the solver's filleted edge (that of its first edge use).
fn filleted_edge_curve<'b>(
    solver: &FilletSolver,
    target: &'b Brep,
) -> Result<(&'b Curve, Extent1d)> {
    let fil_edge = filleted_edge(solver, target)?;
    Ok((
        filleted_curve(target, fil_edge)?,
        edge::interval(target, fil_edge)?,
    ))
}

/// The end of the filleted edge (0 its interval's start, 1 its end) whose point the rail's
/// point at `rail_param` is, within the solver's 3D tolerance, if any: where the round's
/// cross section has shrunk to the edge's end vertex.
fn at_end_vertex(
    solver: &FilletSolver,
    k: &Kernel,
    target: &Brep,
    rail: &Curve,
    rail_param: f64,
) -> Result<Option<usize>> {
    let (edge_curve, ivl) = filleted_edge_curve(solver, target)?;
    let point = rail.evaluate_point(k, rail_param)?;
    for (index, end) in [ivl.min(), ivl.max()].into_iter().enumerate() {
        if point.distance(edge_curve.evaluate_point(k, end)?) <= solver.approx_tol_3d {
            return Ok(Some(index));
        }
    }
    Ok(None)
}

/// A stretch of an off-face run of a closed rail on an open edge that lies in span, where
/// the edge point nearest the rail is not an end ([`beyond_end_section`] finds none). Each
/// bound is the run's own crossing of its face's boundary (`None`) or the cross section of
/// the end of the edge the rail lies past on the far side of that bound (`Some(end)`, 0 the
/// edge's interval's start, 1 its end).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct InSpan {
    from: Option<usize>,
    to: Option<usize>,
}

/// The in-span stretches ([`InSpan`]), in rail order, of a run of `rail` off its face over
/// `pieces`: the run's rail parameter intervals in rail order, one, or two where the run
/// goes across the parameter seam of the closed rail (its last interval, then its first).
///
/// Whether a rail point is in span changes only where the point crosses the cross section
/// of an end (the plane through the end square to the edge there, within
/// [`beyond_end_section`]'s band) or where the nearest edge point jumps to an end (#16654).
/// The run is cut at its crossings of both ends' planes, found exactly by the kernel's
/// curve/plane solve ([`curve_plane_parameters`]), and each part between two cuts is
/// classified at its middle, the run's two ends at themselves, by what
/// [`beyond_end_section`] says there, so a bound means what it means at a crossing. A jump
/// of the nearest point inside one part, with no plane crossing beside it (an arc of more
/// than a half turn only), is not a cut.
fn in_span_stretches(
    solver: &FilletSolver,
    k: &Kernel,
    target: &Brep,
    rail: &Curve,
    pieces: &[Extent1d],
) -> Result<Vec<InSpan>> {
    let (edge_curve, ivl) = filleted_edge_curve(solver, target)?;
    let jets = end_jets(k, edge_curve, &ivl)?;
    // the run's classified points, in rail order
    let mut points = Vec::new();
    let count = pieces.len();
    for (index, piece) in pieces.iter().enumerate() {
        let mut cuts = vec![piece.min(), piece.max()];
        for (end, tangent) in jets {
            cuts.extend(
                curve_plane_parameters(k, rail, piece, end, tangent)?
                    .into_iter()
                    .filter(|&t| t > piece.min() && t < piece.max()),
            );
        }
        cuts.sort_by(f64::total_cmp);
        if index == 0 {
            points.push(piece.min());
        }
        for pair in cuts.windows(2) {
            if let [a, b] = pair {
                points.push(0.5 * (a + b));
            }
        }
        if index + 1 == count {
            points.push(piece.max());
        }
    }
    let mut stretches = Vec::new();
    // the stretch being walked: its first bound
    let mut open: Option<Option<usize>> = None;
    // the end the rail was last found past
    let mut past = None;
    for (index, &t) in points.iter().enumerate() {
        let end = beyond_end_section(solver, k, target, rail, t)?;
        match (end, open) {
            (None, None) => open = Some(if index == 0 { None } else { past }),
            (Some(e), Some(from)) => {
                stretches.push(InSpan { from, to: Some(e) });
                open = None;
            }
            _ => {}
        }
        if end.is_some() {
            past = end;
        }
    }
    if let Some(from) = open {
        stretches.push(InSpan { from, to: None });
    }
    Ok(stretches)
}

/// What the stretches in span ([`in_span_stretches`]) of a rail's run off its face come to
/// ([`judge_in_span`]).
#[derive(Debug, Default)]
struct RunInSpan {
    /// A stretch is off the face between the filleted edge's ends: no corner trims it.
    judged: bool,
    /// Such a stretch goes across the whole span, from one end's cross section to the other's.
    across: bool,
    /// The run's own crossings the corners take over: the rail parameter, and the end.
    passed: Vec<(f64, usize)>,
}

/// Judge the run of `rail` off `face` from the first of `bounds` (where it leaves the face) to
/// the second (where it comes back), each its rail parameter and classification, over `pieces`
/// (as [`in_span_stretches`] takes them), by its stretches in span. One is passed where:
/// - one bound is the cross section of an end E and the other the run's crossing of the face's
///   side edge at E heading out past it (or in from beyond it), which [`run_end_past`] puts past
///   E: the End at E judges what lies past the crossing; or
/// - both bounds are the cross section of the same end E: the off-face loop beyond E dipped
///   across E's normal plane and crossed back past E without touching the face or reaching the
///   other end, so the corner at E trims it before the excursion.
///
/// A run with no stretch in span lies wholly past the ends, which trim it. Any other stretch is
/// off the face between the ends.
#[allow(clippy::too_many_arguments)] // the run's crossings, as `run_end_past` takes them
fn judge_in_span(
    solver: &FilletSolver,
    k: &Kernel,
    target: &Brep,
    face: FaceId,
    rail: &Curve,
    bounds: [(f64, &PointClassification<FilletClassObject>); 2],
    pieces: &[Extent1d],
    run_on: &[RunOnEdge],
) -> Result<RunInSpan> {
    let [leave, back] = bounds;
    let mut run = RunInSpan::default();
    for stretch in in_span_stretches(solver, k, target, rail, pieces)? {
        let (end, (rail_param, at), leaving) = match (stretch.from, stretch.to) {
            (Some(a), Some(b)) if a == b => continue,
            (Some(_), Some(_)) => {
                run.judged = true;
                run.across = true;
                continue;
            }
            (None, None) => {
                run.judged = true;
                continue;
            }
            (None, Some(end)) => (end, leave, true),
            (Some(end), None) => (end, back, false),
        };
        let past = run_end_past(
            solver, k, target, face, rail, rail_param, at, leaving, run_on,
        )?;
        if past == Some(end) {
            run.passed.push((rail_param, end));
        } else {
            run.judged = true;
        }
    }
    Ok(run)
}

/// A crossing of a rail with its face's side edge at an end of the filleted edge that
/// [`FilletSolver::rails_fit_their_faces_judged_with_ops`] passes as past that end (#17646):
/// where the End at that end takes the rail over. Nothing past the check reads it; the
/// session's tests pin it to the End's own rail end.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(not(test), allow(dead_code))] // read only by the session's tests
pub(crate) struct PassedCrossing {
    /// The rail edge in the pseudo B-rep.
    pub(crate) rail: EdgeId,
    /// The crossing's rail parameter.
    pub(crate) rail_param: f64,
    /// The rail point there.
    pub(crate) point: Point3,
    /// The end it is passed to: 0 the filleted edge's interval's start, 1 its end.
    pub(crate) end: usize,
}

impl FilletSolver {
    /// `SmFilletSolver::RailsFitTheirFaces` (the fork's refusal, see the module doc):
    /// whether every rail of this solver's fillet, untrimmed, stays on the face it rolls
    /// on. Each rail is classified against its face. It may run off the face past the
    /// filleted edge's ends (`leaves_past_an_end`) and off across a tangent side edge (a
    /// rollover onto the next face). A rail that is nowhere on its face, or that leaves it
    /// between its ends across an edge that is not tangent (a wall, an opening's rim)
    /// means the blend is larger than the faces: `false`. Touching or running along the
    /// face's boundary is on the face.
    ///
    /// The classification is made as `TestRollOver`'s is and is not kept: each rail's
    /// attached classification is as it was.
    ///
    /// # Errors
    /// Missing rails, faces or edge uses (upstream dereferences them); those of the
    /// classification, the drops and the tangency test.
    pub fn rails_fit_their_faces_with_ops(
        solver: &mut dyn FilletSolverOps,
        k: &Kernel,
        target: &mut Brep,
        fillets: &mut FilletBrep,
        context: &mut impl RailClassificationContext,
    ) -> Result<bool> {
        Self::rails_fit_their_faces_judged_with_ops(solver, k, target, fillets, context, false)
            .map(|judged| judged.fit)
    }

    /// The fork's `RailsFitTheirFaces(rbFit, rbRollsOver, rbIntoMaterial)` (WR-631): as
    /// [`FilletSolver::rails_fit_their_faces_with_ops`], and whether a rail rolls over a
    /// tangent edge, and, when `judge_material`, whether a rail that leaves its face
    /// runs on into the body's material: the edge it leaves across is concave
    /// ([`is_concave_edge`]), or for a rail nowhere on its face (or leaving it where no
    /// edge is classified) the face's edge nearest its point nearest the edge's middle
    /// ([`inside_material`]).
    ///
    /// # Errors
    /// As [`FilletSolver::rails_fit_their_faces_with_ops`]; those of the material
    /// judgements, and `SM_ERR` when the filleted edge's middle does not drop onto a rail
    /// nowhere on its face.
    pub fn rails_fit_their_faces_judged_with_ops(
        solver: &mut dyn FilletSolverOps,
        k: &Kernel,
        target: &mut Brep,
        fillets: &mut FilletBrep,
        context: &mut impl RailClassificationContext,
        judge_material: bool,
    ) -> Result<RailsFit> {
        Self::rails_fit_their_faces_with_crossings_with_ops(
            solver,
            k,
            target,
            fillets,
            context,
            judge_material,
        )
        .map(|(judged, _)| judged)
    }

    /// Not the fork's (SolidCraft #44820): whether a rail of this solver's untrimmed round lies,
    /// at the middle of the filleted edge, past a smooth edge of the face it rolls on and
    /// inside the body behind the face beyond that edge. The caller asks for a convex round with
    /// a rail nowhere on its face.
    ///
    /// Such a round is no cliff overflow. Past a cliff the ball touches the face carried on in the
    /// open, and the round is trimmed where it meets the cliff. Here the body goes on past the
    /// edge, the face beyond bending away from the ball (a flat wall that runs on into a hollow
    /// round), so the band ends inside the body and cuts a notch there. A face beyond that falls
    /// away the other way leaves the rail in the open: not this case. A face beyond in line with
    /// the first (a seam within one plane) has the rail on it, neither inside nor outside: not
    /// this case either.
    ///
    /// Read in the plane square to the edge at its middle, where the ball's section lies: the
    /// first edge of the face the straight way from the edge's middle to the rail crosses. On a
    /// support whose section there is not straight (one curved across the edge) that way crosses
    /// none of its edges within the tolerance, and the answer is `false`.
    ///
    /// # Errors
    /// A filleted edge without a curve; those of the evaluations, the tangency test and the
    /// drops.
    pub(crate) fn rail_behind_the_face_beyond(
        solver: &dyn FilletSolverOps,
        k: &Kernel,
        target: &mut Brep,
        fillets: &FilletBrep,
    ) -> Result<bool> {
        let fil_edge = filleted_edge(solver.solver(), target)?;
        let at = edge::interval(target, fil_edge)?.evaluate(0.5);
        let pv = filleted_curve(target, fil_edge)?.evaluate(k, at, 1, true, false)?;
        let (Some(&middle), Some(&along)) = (pv.first(), pv.get(1)) else {
            return Err(SolidError::blend_null_defect(OP, JET_SHORT));
        };
        let speed = along.length();
        if speed.is_nan() || speed <= EFF_ZERO {
            return Ok(false);
        }
        let along = along.unitize()?;
        let tol = solver.solver().approx_tol_3d.max(target.tolerance());
        let tangency = solver.rollover_tolerance(k, target)?;
        for id in solver.solver().fillet_geoms() {
            let geom = fillets.geom(id)?;
            if geom.fillet_geom_type() != FilletGeomType::Default {
                continue;
            }
            for ii in 0..2 {
                let Some(rail) = geom.rail(ii) else {
                    continue;
                };
                let (Some(curve), Some(face)) = (
                    edge::evaluation_curve(fillets.brep(), rail)?,
                    fillets.fillet_edge(rail)?.original_face(),
                ) else {
                    continue;
                };
                // the rail's point in the section plane, nearest the edge's middle
                let mut contact: Option<(f64, Point3)> = None;
                let whole = curve.natural_interval();
                let crossings = crate::error::ignored(curve_plane_parameters(
                    k, &curve, &whole, middle, along,
                ))?;
                for t in crossings.unwrap_or_default() {
                    let p = curve.evaluate_point(k, t)?;
                    let far = (p - middle).length();
                    if contact.is_none_or(|(least, _)| far < least) {
                        contact = Some((far, p));
                    }
                }
                let Some((far, contact)) = contact else {
                    continue;
                };
                if far.is_nan() || far <= 2.0 * tol {
                    continue;
                }
                let plane = (middle, along);
                let to = (contact - middle, far);
                let crossed = first_edge_on_the_way(k, target, face, fil_edge, plane, to, tol)?;
                let Some((side, t)) = crossed else {
                    continue;
                };
                if !test_manifold_tangent_rollover_at(k, target, side, t, tangency)?.0 {
                    continue;
                }
                for beyond in edge::faces(target, side, None)? {
                    if beyond != face && behind_face(k, target, beyond, contact, tol)? {
                        return Ok(true);
                    }
                }
            }
        }
        Ok(false)
    }

    /// [`FilletSolver::rails_fit_their_faces_judged_with_ops`], and the crossings it
    /// passed at the ends ([`PassedCrossing`]), in the order found.
    ///
    /// # Errors
    /// As [`FilletSolver::rails_fit_their_faces_judged_with_ops`].
    #[allow(clippy::too_many_lines)] // one fork routine
    pub(crate) fn rails_fit_their_faces_with_crossings_with_ops(
        solver: &mut dyn FilletSolverOps,
        k: &Kernel,
        target: &mut Brep,
        fillets: &mut FilletBrep,
        context: &mut impl RailClassificationContext,
        judge_material: bool,
    ) -> Result<(RailsFit, Vec<PassedCrossing>)> {
        let mut passed_crossings = Vec::new();
        let mut fit = true;
        let mut rolls_over = false;
        let mut into_material = false;
        let mut boundaries_into_material = judge_material;
        let mut left_across = Vec::new();
        let mut return_across = Vec::new();
        let mut continued_cliffs = Vec::new();
        let mut across_cliff_join = false;
        let mut crosses_gap = false;
        let mut wraps_past_both_ends = false;
        let mut concave_overflow_trim = false;
        let mut end_rim_passed = false;
        let rides_edges = context.rides_edges();
        let mut ridden_edges = [Vec::new(), Vec::new()];
        let mut could_ride_edge = false;
        let trims_concave_overflow = context.trims_concave_overflow();
        let runs_on_past_gaps = context.runs_on_past_gaps();
        // the filleted edge (a rail that leaves its face across it is not leaving past a cliff)
        let filleted = match solver.solver().edgeuse(0)? {
            Some(u) => eu::edge(target, u)?,
            None => None,
        };
        // A sheet's edge bounds no material: a rail that runs off a sheet's face is cut by the
        // corners and the face's boundary as upstream cuts it, with no cliff to overflow and
        // no body to subtract from (not the fork's, whose `IsConcaveEdge` fails there).
        if let Some(e) = filleted {
            if !edge_bounds_material(target, e)? {
                return Ok((
                    RailsFit {
                        fit: true,
                        rolls_over: false,
                        into_material: false,
                        boundaries_into_material: false,
                        left_across: Vec::new(),
                        return_across: Vec::new(),
                        continued_cliffs: Vec::new(),
                        wraps_past_both_ends: false,
                        concave_overflow_trim: false,
                        end_rim_passed: false,
                        across_cliff_join: false,
                        rides_edge: false,
                        could_ride_edge: false,
                        crosses_gap: false,
                    },
                    passed_crossings,
                ));
            }
        }
        for id in solver.solver().fillet_geoms() {
            if fillets.geom(id)?.fillet_geom_type() != FilletGeomType::Default {
                continue;
            }
            for ii in 0..2 {
                let rail = fillets.geom(id)?.rail(ii).ok_or_else(|| {
                    SolidError::blend_solver(
                        OP,
                        SolverFailure::FilletGeomWithoutRail {
                            fillet_geom: id,
                            side: ii,
                        },
                    )
                })?;
                // Not upstream: a link of a planned End beyond the edge its rail ends on is
                // off its face by construction, and the End trims it; the side's link on the
                // face is the one judged, and a side wholly beyond the End has none
                let rail = if fillets.fillet_edge(rail)?.off_face {
                    match fillets.rail_on_face(id, ii)? {
                        Some(on_face) => on_face,
                        None => continue,
                    }
                } else {
                    rail
                };
                let curve = edge::curve(fillets.brep(), rail)?
                    // a rail edge with no curve is [`FilletSetUp::RailCurve`]
                    .ok_or_else(|| SolidError::blend(OP, BlendFailure::FilletSetUpInvalid(FilletSetUp::RailCurve)))?
                    .clone();
                let face = fillets.fillet_edge(rail)?.original_face().ok_or_else(|| {
                    SolidError::blend_solver(OP, SolverFailure::RailWithoutFace { rail })
                })?;
                let primary = eu::primary_edgeuse(fillets.brep(), rail)?.ok_or_else(|| {
                    SolidError::blend_solver(OP, SolverFailure::RailEdgeUseMissing { rail })
                })?;
                let mate = eu::mate(fillets.brep(), primary)?.ok_or_else(|| {
                    SolidError::blend_solver(OP, SolverFailure::RailEdgeUseMissing { rail })
                })?;
                let mut cc = CurveClassification::new(k);
                cc.reset(
                    k,
                    &ResetOptions {
                        curve: Some(context.rail_curve(rail)),
                        interval: Some(curve.natural_interval()),
                        uv_curve: context.rail_mate_uv_curve(fillets.brep(), mate),
                        zone_tol_3d: solver.solver().approx_tol_3d,
                        ..ResetOptions::default()
                    },
                )?;
                let attached = fillets.fillet_edge_mut(rail)?.curve_class.replace(cc);
                let classified = fillets.with_rail_classification(rail, |pseudo, cc| {
                    context.classify(k, target, pseudo, face, cc)
                });
                let intervals = fillets
                    .fillet_edge(rail)?
                    .curve_class()
                    .map(|cc| cc.intervals().to_vec());
                fillets.fillet_edge_mut(rail)?.curve_class = attached;
                classified?;
                let intervals = intervals
                    .ok_or_else(|| SolidError::blend_null_defect(OP, LENT_CLASSIFICATION))?;

                let mut run_on = match filleted {
                    Some(e) => run_on_edges(target, fillets, context.corners(), e, rail)?,
                    None => Vec::new(),
                };
                let over_a_gap = !run_on.is_empty();
                if let Some(e) = filleted {
                    let rolled = solver.solver().rolled_faces.get(ii).copied().flatten();
                    let own = match solver.solver().edgeuse(ii)? {
                        Some(u) => eu::face(target, u)?,
                        None => None,
                    };
                    if let (Some(own), true) = (own, rolled == Some(face)) {
                        run_on.extend(rolled_side_edges(target, e, own, face)?);
                    }
                }
                let inside_body = match filleted {
                    Some(e) => ends_inside_body(k, target, fillets, context.corners(), e, rail)?,
                    None => [false; 2],
                };
                // the same edges for a run that comes back onto the face, which has crossed a gap
                // in it: none where the round is to run on past the gap
                let across_gap: &[RunOnEdge] = if runs_on_past_gaps { &[] } else { &run_on };

                let n = intervals.len();
                let off_face = |j: usize| {
                    intervals
                        .get(j)
                        .is_some_and(|i| i.mid.point_class() == PointClassType::Unknown)
                };
                let mut on_face = false;
                // A closed rail on an open edge (#17646): its runs off the face are judged
                // by their stretches in span, a run across its parameter seam as one run.
                let natural = curve.natural_interval();
                let closed_rail = match filleted {
                    Some(e) => {
                        edge::start_vertex(target, e)? != edge::end_vertex(target, e)?
                            && curve.is_closed(k, &natural, 0.0)?
                    }
                    None => false,
                };
                let across_seam = closed_rail && n > 1 && off_face(0) && off_face(n - 1);
                // the last interval of the run off the face at the rail's start
                let mut seam_first = 0;
                while across_seam && off_face(seam_first + 1) {
                    seam_first += 1;
                }
                for (j, ivl) in intervals.iter().enumerate() {
                    if ivl.mid.point_class() != PointClassType::Unknown {
                        on_face = true;
                        continue;
                    }
                    // A run of intervals off the face (split where the rail passes through
                    // a point of the face's boundary from outside to outside) leaves the
                    // face once: judged at its first interval, from where it leaves to the
                    // rail's end or start.
                    if j > 0 && off_face(j - 1) {
                        continue;
                    }
                    let mut j_last = j;
                    while off_face(j_last + 1) {
                        j_last += 1;
                    }
                    crosses_gap |= over_a_gap && (closed_rail || (j > 0 && j_last + 1 < n));
                    // the run at the rail's start goes on from the run at its end
                    if across_seam && j == 0 {
                        continue;
                    }
                    let joined = across_seam && j_last + 1 == n;
                    let last = intervals
                        .get(if joined { seam_first } else { j_last })
                        .ok_or_else(|| {
                            SolidError::blend_null_defect(
                                OP,
                                "the run off the face ends past the classification's last \
                             interval: `j_last` advances only while the next interval exists",
                            )
                        })?;
                    // Where the rail leaves the face: the first interval ends there, the
                    // others start.
                    let (leave, d_leave) = if j == 0 && !closed_rail {
                        (&last.end, last.interval.max())
                    } else {
                        (&ivl.start, ivl.interval.min())
                    };
                    // this run leaves past one end and comes back past the other
                    let mut wraps = false;
                    if closed_rail {
                        if let Some((rim, wall)) = continued_cliff_crossing(
                            solver.solver(),
                            k,
                            target,
                            context,
                            &curve,
                            leave,
                            ivl.interval.evaluate(0.5),
                        )? {
                            continued_cliffs.push((rim, wall));
                            across_cliff_join = true;
                            continue;
                        }
                        let d_back = last.interval.max();
                        let pieces = if joined {
                            vec![
                                Extent1d::from_min_max(d_leave, natural.max()),
                                Extent1d::from_min_max(natural.min(), d_back),
                            ]
                        } else {
                            vec![Extent1d::from_min_max(d_leave, d_back)]
                        };
                        // A stretch in span the corners do not trim is off the face between
                        // the ends; a run with none lies wholly past the ends.
                        let run = judge_in_span(
                            solver.solver(),
                            k,
                            target,
                            face,
                            &curve,
                            [(d_leave, leave), (d_back, &last.end)],
                            &pieces,
                            across_gap,
                        )?;
                        for (rail_param, end) in run.passed {
                            passed_crossings.push(PassedCrossing {
                                rail,
                                rail_param,
                                point: curve.evaluate_point(k, rail_param)?,
                                end,
                            });
                        }
                        wraps |= run.across;
                        if !run.judged {
                            continue;
                        }
                    } else if j == 0 || j_last + 1 == n {
                        if let Some((rim, wall)) = continued_cliff_crossing(
                            solver.solver(),
                            k,
                            target,
                            context,
                            &curve,
                            leave,
                            ivl.interval.evaluate(0.5),
                        )? {
                            continued_cliffs.push((rim, wall));
                            across_cliff_join = true;
                            continue;
                        }

                        // A rim can clip the end section even when the crossing projects
                        // beyond the source edge: both walls are recorded before that run is
                        // skipped. Only in a blend's second try (`trims_end_rims`); the first
                        // notes the rim and judges the run as it would without it, so a round
                        // that builds that way keeps its faces.
                        if trims_concave_overflow
                            && !(j == 0 && j_last + 1 == n)
                            && !curve.is_closed(k, &natural, 0.0)?
                        {
                            let walls = match concave_blend_walls_past(
                                solver.solver(),
                                k,
                                target,
                                face,
                                &curve,
                                &[leave],
                                ivl.interval.evaluate(0.5),
                                true,
                            ) {
                                Ok(walls) => walls,
                                Err(e) if e.is_cancelled() => return Err(e),
                                // walls that cannot be read are none: the run is judged without
                                Err(_) => None,
                            };
                            match walls {
                                Some(walls) if context.trims_end_rims() => {
                                    concave_overflow_trim = true;
                                    for wall in walls {
                                        if !continued_cliffs.contains(&wall) {
                                            continued_cliffs.push(wall);
                                        }
                                    }
                                    continue;
                                }
                                Some(_) => end_rim_passed = true,
                                None => {}
                            }
                        }
                        if leaves_past_an_end(
                            solver.solver(),
                            k,
                            target,
                            face,
                            &curve,
                            d_leave,
                            leave,
                            &run_on,
                            inside_body,
                        )? {
                            let fil_edge = filleted_edge(solver.solver(), target)?;
                            if let Some(&end) =
                                side_edge_ends(target, fil_edge, face, leave, &run_on)?.first()
                            {
                                passed_crossings.push(PassedCrossing {
                                    rail,
                                    rail_param: d_leave,
                                    point: curve.evaluate_point(k, d_leave)?,
                                    end,
                                });
                            }
                            continue;
                        }
                        if past_closed_corner(solver.solver(), k, target, &curve, d_leave, j == 0)?
                        {
                            continue;
                        }
                    } else if let Some(end) = run_end_past(
                        solver.solver(),
                        k,
                        target,
                        face,
                        &curve,
                        d_leave,
                        leave,
                        true,
                        across_gap,
                    )? {
                        // A run between two stretches on the face that lies wholly past an
                        // end (it leaves and comes back past that end: through the face's
                        // side edge there, or on or beyond its cross section) is trimmed by
                        // the corner there too (tangency-labs/solidcore#1580; the fork's
                        // `518566f` tried only the first and last runs). A run that leaves
                        // past one end and comes back past the other here is one of an open
                        // rail's, and is judged as the fork judges it
                        // (tangency-labs/solidcore#2175) where it has a stretch in span
                        // (below); a closed rail's is judged by its stretches in span above
                        // (#17646).
                        let back = run_end_past(
                            solver.solver(),
                            k,
                            target,
                            face,
                            &curve,
                            last.interval.max(),
                            &last.end,
                            false,
                            across_gap,
                        )?;
                        if back == Some(end) {
                            continue;
                        }
                        // A run that leaves (or comes back) through an end's vertex itself, where
                        // the round's faces turn tangent and its cross section shrinks to that
                        // vertex (two tubes of one radius), and comes back (or leaves) past the
                        // other end lies past the ends: past that vertex the rail is the
                        // round's run on, which the ends trim (#16654).
                        let d_back = last.interval.max();
                        let pinched_leave =
                            at_end_vertex(solver.solver(), k, target, &curve, d_leave)?;
                        let pinched_back =
                            at_end_vertex(solver.solver(), k, target, &curve, d_back)?;
                        if (pinched_leave == Some(end) && back.is_some())
                            || back.is_some_and(|b| pinched_back == Some(b))
                        {
                            continue;
                        }
                        // A run that leaves past one end and comes back past the other across
                        // the face's one side edge that joins both ends (a loop of the filleted
                        // edge and one other: a notch across a closed outline's seam), with no
                        // stretch in span (where the edge point nearest the rail is not an end),
                        // lies in the end face between the ends, which the corners there trim,
                        // as a closed rail's run wholly past its ends is (#17646): the extension
                        // past one end crosses the short gap to the other and comes back onto
                        // its face just beyond it (SolidCraft #19684). A run past an end only by
                        // its cross section has run on along the face past the other end, where
                        // the next edge of the loop is, and is judged.
                        if back.is_some() {
                            let fil_edge = filleted_edge(solver.solver(), target)?;
                            let left = side_edge_ends(target, fil_edge, face, leave, across_gap)?;
                            let came =
                                side_edge_ends(target, fil_edge, face, &last.end, across_gap)?;
                            // the side edges it crosses leaving and coming back stand at the two
                            // ends between them: the side edge joining both (a loop of the edge
                            // and one other), or the side edges of the gap between the ends (a
                            // wall a notch cuts, its edges at either end of the gap: SolidCraft
                            // #19691, the chamfer of a rim one edge and a notch's arc)
                            let across_the_gap = !left.is_empty()
                                && !came.is_empty()
                                && [0, 1].iter().all(|i| left.contains(i) || came.contains(i));
                            let run = [Extent1d::from_min_max(d_leave, d_back)];
                            // Not upstream (T-7073): a chamfer held at every station whose rail
                            // leaves and comes back across one side edge at an end (a sloped
                            // boss's top cut by a slot: its rail on the plane, run on past the
                            // ends at the setback held, reaches that edge between the ends'
                            // planes, where a rail of one offset, whose setback falls towards
                            // the ends, leaves past them) lies off the face only beyond that
                            // edge: the end's corner trims it there.
                            let left_edge = match (leave.point_class(), leave.object()) {
                                (PointClassType::Edge, Some(o)) => match o.target_entity()? {
                                    EntityRef::Edge(e) => Some(e),
                                    _ => None,
                                },
                                _ => None,
                            };
                            let came_edge = match (last.end.point_class(), last.end.object()) {
                                (PointClassType::Edge, Some(o)) => match o.target_entity()? {
                                    EntityRef::Edge(e) => Some(e),
                                    _ => None,
                                },
                                _ => None,
                            };
                            let one_side_edge = solver.solver().station_size().is_some()
                                && !left.is_empty()
                                && left_edge.is_some()
                                && left_edge == came_edge;
                            if one_side_edge {
                                continue;
                            }
                            // Not the fork's (SolidCraft #32866): a run that crosses the
                            // face's side edge at one end, heading out past that end (or in
                            // from beyond it), and whose other crossing is on no side edge of
                            // this edge, lies past that one end: the rail's run on beyond the
                            // end crosses a gap in the face (a notch that cuts the edge
                            // short) and meets the face again at the gap's far wall, where
                            // another edge ends. Only the cross section test spoke for the
                            // other end there (the edge point nearest the far wall is the
                            // edge's other end once the gap is wider than the way from that
                            // wall to it), and with no stretch in span between the crossings
                            // but one the corner there trims the rail never came back
                            // alongside the edge to reach it.
                            let out_past = past_end_through_side_edge(
                                k, target, fil_edge, face, &curve, d_leave, leave, true, across_gap,
                            )?;
                            let in_past = past_end_through_side_edge(
                                k, target, fil_edge, face, &curve, d_back, &last.end, false,
                                across_gap,
                            )?;
                            let past_one_end = (out_past.is_some() && came.is_empty())
                                || (in_past.is_some() && left.is_empty());
                            // A side edge that slopes back under the filleted edge (a notch's
                            // wall across a round rim) is crossed before the end's cross
                            // section: the stretch from the crossing to that section is in
                            // span, and the corner there trims it, as on a closed rail
                            // (SolidCraft #38178).
                            if across_the_gap || past_one_end {
                                let spans = judge_in_span(
                                    solver.solver(),
                                    k,
                                    target,
                                    face,
                                    &curve,
                                    [(d_leave, leave), (d_back, &last.end)],
                                    &run,
                                    across_gap,
                                )?;
                                if !spans.judged {
                                    for (rail_param, end) in spans.passed {
                                        passed_crossings.push(PassedCrossing {
                                            rail,
                                            rail_param,
                                            point: curve.evaluate_point(k, rail_param)?,
                                            end,
                                        });
                                    }
                                    continue;
                                }
                            }
                        }
                        wraps = back.is_some();
                    }
                    let side = match (leave.point_class(), leave.object()) {
                        (PointClassType::Edge, Some(o)) => match o.target_entity()? {
                            EntityRef::Edge(e) => Some(e),
                            _ => None,
                        },
                        _ => None,
                    };
                    // A rail that leaves its face across the filleted edge itself crosses
                    // where the two faces meet, not a cliff: the faces turn tangent there
                    // (the blend's section closes up at an end), and the corner at that end
                    // trims the fillet as upstream does. No overflow construction applies.
                    if side.is_some() && side == filleted {
                        continue;
                    }
                    if let Some(side) = side {
                        let tolerance = solver.rollover_tolerance(k, target)?;
                        if test_manifold_tangent_rollover_at(
                            k,
                            target,
                            side,
                            leave.t_param(),
                            tolerance,
                        )?
                        .0
                        {
                            rolls_over = true;
                            continue; // a rollover onto the next face
                        }
                    }
                    // Not the fork's (owner 2026-12-06: overflow builds): a
                    // concave blend (one that adds material) whose rail runs off its face
                    // across convex rims fills the void past them only up to the walls
                    // beyond them: each wall, a plane, is continued into the void and trims
                    // the blend there, as a cliff joined to the next span does
                    // (`continued_cliff_crossing`). The run's two ends: on a closed rail
                    // that starts or ends off the face, the run goes on across the rail's
                    // start, and its other end is the other run's. Off
                    // (`RailClassificationContext::trims_concave_overflow`) only for the ops
                    // blend's retry of a blend that took this trim and then failed: it gets
                    // main's refusal.
                    if side.is_some() && !closed_rail && trims_concave_overflow {
                        let closed_curve = curve.is_closed(k, &natural, 0.0)?;
                        let ends: Vec<&PointClassification<FilletClassObject>> =
                            if j == 0 && j_last + 1 == n {
                                Vec::new()
                            } else if j == 0 {
                                let mut k0 = n.saturating_sub(1);
                                while k0 > j_last + 1 && off_face(k0 - 1) {
                                    k0 -= 1;
                                }
                                if closed_curve && n > 1 && off_face(n - 1) {
                                    intervals
                                        .get(k0)
                                        .map(|i| vec![&last.end, &i.start])
                                        .unwrap_or_default()
                                } else {
                                    vec![&last.end]
                                }
                            } else if j_last + 1 == n {
                                let mut k1 = 0;
                                while k1 + 1 < j && off_face(k1 + 1) {
                                    k1 += 1;
                                }
                                if closed_curve && n > 1 && off_face(0) {
                                    intervals
                                        .get(k1)
                                        .map(|i| vec![&ivl.start, &i.end])
                                        .unwrap_or_default()
                                } else {
                                    vec![&ivl.start]
                                }
                            } else {
                                vec![&ivl.start, &last.end]
                            };
                        if !ends.is_empty() {
                            if let Some(walls) = concave_blend_walls_past(
                                solver.solver(),
                                k,
                                target,
                                face,
                                &curve,
                                &ends,
                                ivl.interval.evaluate(0.5),
                                false,
                            )? {
                                concave_overflow_trim = true;
                                for wall in walls {
                                    if !continued_cliffs.contains(&wall) {
                                        continued_cliffs.push(wall);
                                    }
                                }
                                continue;
                            }
                        }
                    }
                    // Not the fork's (#16948): a concave round's run off its face between the
                    // edge's ends that leaves it and comes back onto it across the same sharp
                    // edge, convex where the rail crosses it, whose face beyond carries on as no
                    // plane, cylinder or cone rides that edge ([`edge_ride`]): no wall carried
                    // on trims it, and the rollover recovery puts the run's ball on its pipe.
                    // Not an overflow; taken only where asked for
                    // (`RailClassificationContext::rides_edges`), else noted for the caller to
                    // ask, and with the trim (off for the ops blend's retry)
                    if trims_concave_overflow && !closed_rail && j > 0 && j_last + 1 < n {
                        let back = match (last.end.point_class(), last.end.object()) {
                            (PointClassType::Edge, Some(o)) => match o.target_entity()? {
                                EntityRef::Edge(e) => Some(e),
                                _ => None,
                            },
                            _ => None,
                        };
                        if let Some(out) = side.filter(|&out| back == Some(out)) {
                            if !is_concave_edge_at(k, target, out, leave.t_param())?
                                && !is_concave_edge_at(k, target, out, last.end.t_param())?
                            {
                                if !rides_edges {
                                    could_ride_edge |=
                                        ride_beyond(&*solver, k, target, face, out)?.is_some();
                                } else if edge_ride(&*solver, k, target, face, out, ii)?.is_some() {
                                    if let Some(ridden) = ridden_edges.get_mut(ii) {
                                        ridden.push(out);
                                    }
                                    continue;
                                }
                            }
                        }
                    }
                    fit = false;
                    left_across.push(side);
                    let leaves_into_material = judge_material
                        && match side {
                            Some(edge) => is_concave_edge_at(k, target, edge, leave.t_param())?,
                            None => false,
                        };
                    boundaries_into_material &= leaves_into_material;
                    if (j > 0 && j_last + 1 < n) || closed_rail {
                        let returns_across = match (last.end.point_class(), last.end.object()) {
                            (PointClassType::Edge, Some(object)) => match object.target_entity()? {
                                EntityRef::Edge(edge) => Some(edge),
                                _ => None,
                            },
                            _ => None,
                        };
                        boundaries_into_material &= judge_material
                            && match returns_across {
                                Some(edge) => {
                                    is_concave_edge_at(k, target, edge, last.end.t_param())?
                                }
                                None => false,
                            };
                        return_across.push(returns_across);
                    }
                    // only a run that is itself judged off its face (not one passed over
                    // above as trimmed, tangent at the filleted edge or rolled over)
                    if wraps {
                        wraps_past_both_ends = true;
                    }
                    if judge_material {
                        // the edge it leaves across (or the face's edge nearest where it leaves)
                        let inside = if side.is_some() {
                            leaves_into_material
                        } else {
                            let leave_point = curve.evaluate_point(k, d_leave)?;
                            inside_material(k, target, face, leave_point)?
                        };
                        if inside {
                            into_material = true;
                        }
                    }
                }
                // Not the fork's (#24779): a concave chamfer's rail nowhere on its face, which
                // is narrower than the chamfer everywhere, fills the void over the face up to
                // the walls past its rims: each continued trims it (the concave overflow trim,
                // off as above for the ops blend's retry).
                if !on_face && !closed_rail && trims_concave_overflow {
                    let walls = match concave_blend_rims_of_face(solver.solver(), k, target, face)?
                    {
                        Some(walls) => Some(walls),
                        // a round that touches a rim beside an end of its edge
                        None => {
                            concave_round_rims_touched(solver.solver(), k, target, face, &curve)?
                        }
                    };
                    if let Some(walls) = walls {
                        concave_overflow_trim = true;
                        for wall in walls {
                            if !continued_cliffs.contains(&wall) {
                                continued_cliffs.push(wall);
                            }
                        }
                        continue;
                    }
                }
                if !on_face {
                    fit = false;
                    boundaries_into_material = false;
                    left_across.push(None);
                    if judge_material {
                        // the rail's point nearest the middle of the filleted edge
                        let fil_edge = filleted_edge(solver.solver(), target)?;
                        let fil_curve = filleted_curve(target, fil_edge)?;
                        let mid = fil_curve
                            .evaluate_point(k, edge::interval(target, fil_edge)?.evaluate(0.5))?;
                        let dropped = curve.drop_point(
                            k,
                            &curve.natural_interval(),
                            mid,
                            None,
                            BIG_DOUBLE,
                            None,
                            SolverOperation::Minimize,
                        )?;
                        if !dropped.success {
                            return Err(SolidError::blend_solver(
                                OP,
                                SolverFailure::EdgeMiddleDoesNotDropOnRail,
                            ));
                        }
                        let on_rail = curve.evaluate_point(k, dropped.parameter)?;
                        if inside_material(k, target, face, on_rail)? {
                            into_material = true;
                        }
                    }
                }
            }
        }
        let rides_edge = ridden_edges.iter().any(|e| !e.is_empty());
        if rides_edges {
            solver.solver_mut().ridden_edges = ridden_edges;
        }
        Ok((
            RailsFit {
                fit,
                rolls_over,
                into_material,
                boundaries_into_material,
                left_across,
                return_across,
                continued_cliffs,
                wraps_past_both_ends,
                concave_overflow_trim,
                end_rim_passed,
                across_cliff_join,
                rides_edge,
                could_ride_edge,
                crosses_gap,
            },
            passed_crossings,
        ))
    }
}
