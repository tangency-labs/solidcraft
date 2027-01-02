//! A round rolls over a smooth far edge of its face, the whole length (not upstream;
//! solidcore-native), and a chamfer the same way (#3465: its linear section joins the feet of
//! the point a fixed offset from each face, so it rolls as the ball does), and so does a
//! curvature round of a concave edge, whose section joins them too: before its trace, a
//! round's solver rolls its ball on the face beyond on
//! each side where the ball's contact lies past the face's smooth far edge all along the
//! round's edge. A lone round is decided in closed form, along a straight edge between faces
//! each a plane or a circular cylinder parallel to it only
//! ([`crate::blend::fillet_tangent_rollover::tangent_rollover_supports`]), and so is a round of
//! several along such an edge that no other round meets (#18411), another round's edge on
//! the face it rolls onto counting only at the rolled edge's ends or where that round rolls
//! over the same edge (#18830: the two sides of a slot beside a hole's seam; the bands' check
//! then compares the two rounds on that face, #19242); any other round of
//! several, such as one of a chain, from its ball's sections along its edge
//! (`rails_wholly_past`, upstream's unimplemented tangent case of
//! `SmFilletSolver::ProcessFullRollOver`).
//!
//! | Rust                                     | Upstream |
//! |------------------------------------------|----------|
//! | `FilletSession::roll_over_tangent_edges`, `round_apart`, `rounds_ends`, `face_vertices` (private) | none |
//! | `rails_wholly_past`, `sides_wholly_off`, `rail_starts_at_a_joint`, `carried` (private) | none (the tangent case `ProcessFullRollOver` refuses as "Unimplemented Tangent Rollover Case") |
//! | `is_ball_at`, `contact_at`, `offset_proved_regular`, `offset_proved_on_meridian`, `nurb_offset_unfolded` (private) | none |
//! | `SessionObjects::rolled_rails_on_their_faces`, `rail_within_face`, `rail_clear_of` (private) | none |
//!
//! The sections only propose such a rollover: it is accepted after the trace, once each rolled
//! rail, as trimmed, is proved on the face beyond (`rail_within_face`: a point of it on the
//! face, and the whole rail farther than the solver's fit tolerance and twice the face's
//! largest edge tolerance (each at least the body's tolerance) from every other face across an
//! edge of the face, by the certified distance bounds of [`crate::query::distance_bound`] on
//! the rail's Bézier pieces), or the blend is refused. The proposal's "the face beyond's offset
//! by the ball does not fold" is a bound too (`nurb_offset_unfolded`: `I - d II` positive
//! definite at every point of the face's parameter box, by rounded interval arithmetic).
//!
//! Deviations: none of upstream's; there is no recursion (the rail's pieces wait on a stack, at
//! most `RAIL_PIECES` of them for each face, each halved at most `RAIL_DEPTH` times; the fold
//! bound's boxes likewise, at most `FOLD_BOXES`, each halved at most `FOLD_DEPTH` times).

use std::collections::BTreeMap;
use std::rc::Rc;

use super::ball_regular::{ball_section_at, ball_section_from, ops_of, set_ball_radius};
use super::fit_size::{circle_of, support_of, Support};
use super::trim_at_creases::curve_plane_crossings;
use super::{FilletObject, FilletSession, PastWalls, SessionObjects, SolverObject};
use crate::blend::contact_crossings::{END_CLEARANCE, END_STUB};
use crate::blend::edge_support::{
    edge_pipe_between, held_by_edge, outward_normal_near, EdgeSupport, FanParameter, FanReach,
    CURVE_TOL, LINE_SAMPLES,
};
use crate::blend::fillet_custom_solver::{OffsetSurface, SurfaceId};
use crate::blend::fillet_geom::p1::{FilletBrep, FilletGeomType, FilletSolverId, FilletVertexType};
use crate::blend::fillet_solver::p1::{
    manifold_turn_at, test_manifold_tangent_rollover, FilletSolver, FilletSurfaceGenerator,
    FilletSurfaceGeneratorType, OffsetSurfaceSlot, RolledEdge, RolloverProof, SeamDomain,
};
use crate::blend::fillet_solver::p5::edge_ride::balls_held_by_edge;
use crate::blend::fillet_solver::p5::{edge_bounds_material, is_concave_edge};
use crate::blend::fillet_tangent_rollover::{
    band_within_own_face, carried_flat_offsets, contact_still_on_cylinder, flat_past_round_sides,
    planar_section, tangent_rollover_supports, CarriedFlat, Rollover,
};
use crate::curve::curve::p9::CurveSolveOptions;
use crate::curve::curve::{Curve, CurveKind};
use crate::error::blend::BlendFailure;
use crate::error::{ignored, EntityRef, Failure, Result, SolidError, SM_ERR, SM_ERR_NULL_POINTER};
use crate::geom::expansion as exact;
use crate::geom::extent1d::Extent1d;
use crate::geom::extent2d::Extent2d;
use crate::geom::extent3d::Extent3d;
use crate::geom::global_solver::{SolutionRequested, SolverOperation};
use crate::geom::tol::ANG_TOL_RAD;
use crate::intersect::point_class::{PointClassType, PointClassification};
use crate::intersect::surface_intersector::p1::{SrfIndex, TsectPnt};
use crate::kernel::Kernel;
use crate::math::{Point2, Point3, Vec3, EFF_ZERO};
use crate::nurbs::knots::Side as KnotSide;
use crate::query::api_queries::edge_bounding_box;
use crate::surface::offset_surface::SS_UNKNOWN;
use crate::surface::procedural_blend::chamfer::ChamferDefinition;
use crate::surface::surface::p2::SurfaceKind;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::Surface;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::face::p1 as face_p1;
use crate::topology::face::p4 as face_p4;
use crate::topology::{edge, Brep, EdgeId, FaceId, VertexId};

const OP: &str = "blend::fillet_executive::session::tangent_rollover";

/// The greatest sine between two directions for them to be taken as one.
const SAME_AXIS: f64 = 1e-9;

/// A reviewed defect of the roll-over ([`BlendFailure::Defect`]), `why` saying why, with
/// `status` (`SM_ERR`, or `SM_ERR_NULL_POINTER` for upstream's `NER`). Its origin is the
/// caller's line.
#[track_caller]
fn defect(why: &'static str, status: i32) -> SolidError {
    Failure::new(OP, BlendFailure::Defect { why })
        .with_status(status)
        .into_error()
}

/// The refusal of a round whose ball cannot ride the edge it is asked to
/// ([`crate::blend::ride_to_point`]): its rail leaves the face it rolls on, as without the ride.
#[track_caller]
fn ride_refused() -> SolidError {
    Failure::new(
        OP,
        BlendFailure::NoRoom(crate::error::blend::NoRoomReason::RailLeavesFace),
    )
    .into_error()
}

/// Why a constant round's solver has both offset surfaces: the solver is set up with one on
/// each side, and a roll-over replaces one, never removes it.
const SOLVER_OFFSETS: &str = "a round's solver has no offset surface on a side: the solver is set \
     up with one on each side, and a roll-over replaces one, never removes it";

/// Whether `edge` is geometrically curved along its interval (rather than a straight line
/// segment, regardless of curve kind or parameterization speed), so the closed-form straight-edge
/// rollover [`tangent_rollover_supports`] does not cover it.
///
/// # Errors
/// Those of the curve lookup, interval lookup, and evaluations.
fn edge_is_curved(k: &Kernel, target: &Brep, edge: EdgeId) -> Result<bool> {
    let Some(curve) = edge::evaluation_curve(target, edge)? else {
        return Ok(false);
    };
    if ignored(curve.is_line(k, LINE_SAMPLES, CURVE_TOL))?
        .flatten()
        .is_some()
    {
        return Ok(false);
    }
    let ivl = edge::interval(target, edge)?;
    let (t0, t1) = (ivl.min(), ivl.max());
    if !t0.is_finite() || !t1.is_finite() || t0 >= t1 {
        return Ok(false);
    }
    let p0 = curve.evaluate_point(k, t0)?;
    let p1 = curve.evaluate_point(k, t1)?;
    let chord = p1 - p0;
    let len = chord.length();
    let tol = target.tolerance().max(1.0e-6);
    if !len.is_finite() || len <= tol {
        for frac in [0.25, 0.5, 0.75] {
            let pt = curve.evaluate_point(k, ivl.evaluate(frac))?;
            if pt.distance(p0) > tol {
                return Ok(true);
            }
        }
        return Ok(false);
    }
    let dir = chord * (1.0 / len);
    for i in 1..10_u32 {
        let t = ivl.evaluate(f64::from(i) / 10.0);
        let pt = curve.evaluate_point(k, t)?;
        let v = pt - p0;
        let off_line = (v - dir * v.dot(dir)).length();
        if off_line > tol {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The vertices of the edges of `face`.
///
/// # Errors
/// Those of the topology queries.
fn face_vertices(target: &Brep, face: FaceId) -> Result<Vec<VertexId>> {
    let mut out = Vec::new();
    for e in face_p4::edges(target, face, None, false, None)? {
        out.extend(edge::vertices(target, e, None)?.into_iter().flatten());
    }
    Ok(out)
}

/// A round's closed-form decision ([`tangent_rollover_supports`]): the face it rolls onto on
/// each side, or `None` for a round outside the sections it decides.
type Decision = Option<[Option<Rollover>; 2]>;

/// Whether a round of several is apart from the others ([`FilletSession::round_apart`]).
#[derive(Clone, Copy, PartialEq, Eq)]
enum Apart {
    /// Another round meets it where its rollover would not be checked: decided by its ball's
    /// sections.
    No,
    /// No other round reaches its band on a face it may roll off, nor a face it may
    /// roll onto other than away from the edge it rolls over (where the bands' check compares
    /// that round's band with this round's rolled rail).
    Clear,
}

/// The strip of space a convex circular round between two planes cuts away, square to the plane
/// of its held rail. A ball tangent to that plane lies wholly on its centre's side, so the cut
/// begins at the plane. It ends at the contact on the shared plane, where the cut is the
/// triangle's between the edge and the two contacts at most; a round that rolls on past the
/// shared plane is given no end.
struct Strip {
    /// A point of the held plane.
    from: Point3,
    /// The held plane's normal, towards the ball's centre.
    normal: Vec3,
    /// The contact on the shared plane, `None` for a round that rolls off it.
    to: Option<Point3>,
}

/// Whether `ahead` lies past `behind` along `n` by more than `gap`: an exact predicate.
fn lies_past(ahead: Point3, behind: Point3, n: Vec3, gap: f64) -> bool {
    let (Some(a), Some(b)) = (exact::dot(ahead, n), exact::dot(behind, n)) else {
        return false;
    };
    let gap = exact::sub(&exact::sub(&a, &b), &[gap]);
    gap.iter().all(|x| x.is_finite()) && exact::sign(&gap) > 0
}

impl Strip {
    /// Whether this strip and `other` lie apart by more than `gap`. Strips of planes that are
    /// not parallel are not told apart.
    fn apart_from(&self, other: &Self, gap: f64) -> bool {
        let n = self.normal;
        let (Some(cross), Some(dot)) = (exact::cross(n, other.normal), exact::dot(n, other.normal))
        else {
            return false;
        };
        if !cross.iter().all(|c| exact::is_zero(c)) {
            return false;
        }
        // the other strip's two sides along this one's normal
        let (low, high) = match exact::sign(&dot) {
            0 => return false,
            sign if sign < 0 => (other.to, Some(other.from)),
            _ => (Some(other.from), other.to),
        };
        high.is_some_and(|high| lies_past(self.from, high, n, gap))
            || matches!((low, self.to), (Some(low), Some(to)) if lies_past(low, to, n, gap))
    }

    /// Whether the straight edge `e` lies wholly on one side of this strip, by more than `gap`.
    ///
    /// # Errors
    /// Those of the edge's interval and its curve's evaluation.
    fn clear_of_edge(&self, k: &Kernel, target: &Brep, e: EdgeId, gap: f64) -> Result<bool> {
        let Some(curve) = edge::curve(target, e)? else {
            return Ok(false);
        };
        if !matches!(curve.kind(), CurveKind::Line(_)) {
            return Ok(false);
        }
        let span = edge::interval(target, e)?;
        let ends = [
            curve.evaluate_point(k, span.min())?,
            curve.evaluate_point(k, span.max())?,
        ];
        let n = self.normal;
        Ok(ends.iter().all(|&p| lies_past(self.from, p, n, gap))
            || self
                .to
                .is_some_and(|to| ends.iter().all(|&p| lies_past(p, to, n, gap))))
    }
}

/// The [`Strip`] of a round between the plane `shared` and another plane, its held one, where
/// its rail on the held plane stays there and its rail on `shared` stays too or rolls onto a
/// prismatic support. This needs neither a radius bound nor a sampled rail. `None` for any other
/// round, one whose contact lies past the end of `shared` among them
/// ([`band_within_own_face`]) and one that rolls off it by less than the body's tolerance can
/// tell ([`contact_still_on_cylinder`]), which keeps the joint section construction.
///
/// # Errors
/// Those of the topology queries, the tangency test and the round's section.
fn strip_of(
    k: &Kernel,
    target: &mut Brep,
    shared: FaceId,
    (inputs, decision): (&Inputs, Decision),
    tangency: &mut Tangency,
) -> Result<Option<Strip>> {
    k.check_cancelled(OP)?;
    let Some(rollovers) = decision else {
        return Ok(None);
    };
    if inputs.not_circular
        || !rollovers
            .iter()
            .flatten()
            .all(|r| r.prismatic_beyond && !r.onto_edge)
        || !matches!(
            edge::curve(target, inputs.edge)?.map(Curve::kind),
            Some(CurveKind::Line(_))
        )
    {
        return Ok(None);
    }
    let [o0, o1] = inputs.offsets;
    let radius = o0.abs();
    if !radius.is_finite() || radius <= 0.0 || o1.abs() != radius {
        return Ok(None);
    }
    let [f0, f1] = inputs.faces;
    let [r0, r1] = rollovers;
    let (held, offset, held_roll, rail, shared_offset, shared_roll) =
        if f0 == shared && f1 != shared {
            (f1, o1, r1, 0, o0, r0)
        } else if f1 == shared && f0 != shared {
            (f0, o0, r0, 1, o1, r1)
        } else {
            return Ok(None);
        };
    if held_roll.is_some() {
        return Ok(None);
    }
    let surface = |face| crate::topology::face::p2::surface(target, face);
    let (Some(shared_surface), Some(held_surface)) = (surface(shared)?, surface(held)?) else {
        return Ok(None);
    };
    let (SurfaceKind::Plane(_), SurfaceKind::Plane(plane)) =
        (shared_surface.kind(), held_surface.kind())
    else {
        return Ok(None);
    };
    let from = plane.evaluate_point_fast(Point2::new(0.0, 0.0));
    let normal = plane.evaluate_normal() * offset.signum();
    let Some(section) = planar_section(k, target, inputs.edge, inputs.faces, inputs.offsets)?
    else {
        return Ok(None);
    };
    let Some(contact) = section.contact(rail, shared_offset) else {
        return Ok(None);
    };
    let to = if let Some(roll) = shared_roll {
        // Past the smooth edge by a hair, a round rolled over it has a sliver between two edges
        // and is refused; the joint construction takes its contact on the plane.
        if contact_still_on_cylinder(k, target, &section, roll.face, contact)? {
            return Ok(None);
        }
        None
    } else {
        // Past the plane's own end the round holds the sharp corner there, which only the
        // construction of a round on its own does.
        if !band_within_own_face(target, &section, inputs.edge, shared, contact)? {
            return Ok(None);
        }
        Some(contact)
    };
    // A partial-length seam on the held plane is outside the closed decision.
    // It must not let this rail roll off the separating plane during the trace.
    if smooth_edges(k, target, held, inputs.tangency, inputs.edge, tangency)?
        .iter()
        .any(|&(e, _)| e != inputs.edge)
    {
        return Ok(None);
    }
    Ok(Some(Strip { from, normal, to }))
}

/// Whether a round decided as `sides` rolls off `face` onto a prismatic support.
fn rolls_off(inputs: &Inputs, sides: Decision, face: FaceId) -> bool {
    sides.is_some_and(|sides| {
        inputs
            .faces
            .iter()
            .zip(sides)
            .any(|(&from, rollover)| from == face && rollover.is_some_and(|r| r.prismatic_beyond))
    })
}

/// Whether two rounds sharing the plane `shared` are independent: both convex, and their
/// [`Strip`]s apart by more than twice the body's tolerance, which also keeps their trims apart.
///
/// # Errors
/// Those of [`strip_of`] and of the convexity tests.
fn separate_rounds(
    k: &Kernel,
    target: &mut Brep,
    shared: FaceId,
    pair: [(&Inputs, Decision); 2],
    tangency: &mut Tangency,
) -> Result<bool> {
    let [a, b] = pair;
    let gap = 2.0 * target.tolerance();
    let Some(own) = strip_of(k, target, shared, a, tangency)? else {
        return Ok(false);
    };
    let Some(other) = strip_of(k, target, shared, b, tangency)? else {
        return Ok(false);
    };
    if !own.apart_from(&other, gap) {
        return Ok(false);
    }
    let copy = tangency.concavity_copy(k, target)?;
    for (inputs, _) in pair {
        if !edge_bounds_material(copy, inputs.edge)? || is_concave_edge(k, copy, inputs.edge)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The intervals a round's edge is cut into to tell where its ball's contacts lie: the ball's
/// section is solved at each cut, the edge's ends among them.
const SAMPLES: u32 = 16;

/// What a solver rolls over with: its filleted edge, the face of each rail's edge use, each
/// rail's signed offset and the tangency tolerance.
#[allow(clippy::struct_excessive_bools)] // independent facts about one round
pub(super) struct Inputs {
    pub(super) edge: EdgeId,
    pub(super) faces: [FaceId; 2],
    pub(super) offsets: [f64; 2],
    pub(super) tangency: f64,
    /// A chamfer's linear section, or a curvature round's: it rolls over a smooth far edge only,
    /// never onto a sharp one. There a concave chamfer keeps the cliff edge and ends flush with the
    /// wall continued (docs/generic-blend.md §3.4), and a curvature round has no face whose
    /// curvature it could take up.
    pub(super) not_circular: bool,
    /// A chamfer's linear section alone (not a curvature round's): adding material and rolled over
    /// a convex crease between flat faces ([`adds_past_crease`]), it keeps its own flat
    /// ([`carried_flat_offsets`]).
    pub(super) chamfer: bool,
    /// The session builds the pieces of edges split where their ball's contact crosses a
    /// tangent seam (`FilletSession::set_seam_split`): only then does a piece's end on that
    /// seam roll over as such (the section walk, [`end_contact_beside`], [`end_on_far_edge`],
    /// the second hop and the other side's trial in [`rails_wholly_past`], and
    /// [`seam_section_end`]); every other round rolls over as before.
    pub(super) seam_split: bool,
    /// The edge is a piece whose ball rides an edge up to the point where the face beside it
    /// closes ([`crate::blend::ride_to_point`], #16948): its pipe runs past the faces' normals,
    /// as a ride's between two crossings does.
    pub(super) rides: bool,
}

impl FilletSession<'_> {
    /// Note the widths of completed chamfers after either pretrace or partial rollover.
    /// The original edge's wedge does not change when a rail moves onto another support,
    /// so measuring only that wedge misses the loss of setback (#41948).
    ///
    /// This is advisory: an unavailable distance must not refuse a solid that built.
    /// Failed blend attempts discard their notes through `noting_narrow_rims`.
    ///
    /// # Errors
    /// A cancellation of the distance query.
    pub(super) fn note_rolled_chamfer_widths(&self, k: &Kernel) -> Result<()> {
        for object in &self.executive.solvers {
            let FilletObject::Solver(id) = *object else {
                continue;
            };
            match self.note_rolled_chamfer_width(k, id) {
                Err(error) if error.is_cancelled() => return Err(error),
                Ok(()) | Err(_) => {}
            }
        }
        Ok(())
    }

    fn note_rolled_chamfer_width(&self, k: &Kernel, id: FilletSolverId) -> Result<()> {
        let base = self.objects.solver(id)?.base();
        let Some(chamfer) = base.chamfer else {
            return Ok(());
        };
        // Conics share the size preparation. A curved-section conversion stores equivalent
        // planar sizes, not the asked setbacks, so those cannot be compared here either. A
        // chamfer kept as its own flat past a crease is the flat asked for, and its definition
        // counts its setbacks from where the faces it was rolled onto cross, not from the edge.
        if base.chamfer_on_curves
            || base.chamfer_kept_flat
            || base.fsg != Some(FilletSurfaceGenerator::Linear)
        {
            return Ok(());
        }
        let Some(edgeuse) = base.edgeuse(0)? else {
            return Ok(());
        };
        let Some(original) = eu1::edge(self.objects.target, edgeuse)? else {
            return Ok(());
        };
        let Some(edge_curve) = edge::evaluation_curve(self.objects.target, original)? else {
            return Ok(());
        };
        let edge_interval = edge::interval(self.objects.target, original)?;
        for id in base.fillet_geoms() {
            let geom = self.objects.pseudo.geom(id)?;
            if geom.fillet_geom_type() != FilletGeomType::TangentRollover
                && base.rolled_faces.iter().all(Option::is_none)
            {
                continue;
            }
            // Check both rails: replacing one support also moves the foot on the other.
            // The preparation puts the definition's setbacks in this same rail order.
            for (side, asked) in chamfer.setbacks().into_iter().enumerate() {
                let others = if side == 0 {
                    &geom.other_rails1
                } else {
                    &geom.other_rails2
                };
                for rail in geom.rail(side).into_iter().chain(others.iter().copied()) {
                    let Some(curve) = edge::evaluation_curve(self.objects.pseudo.brep(), rail)?
                    else {
                        continue;
                    };
                    // Measure the topological rail, not any extension of its backing curve.
                    // This also applies to the extra rails split off during recovery.
                    let rail_interval = edge::interval(self.objects.pseudo.brep(), rail)?;
                    let solutions = curve.global_curve_solve::<NoObject>(
                        k,
                        &rail_interval,
                        &edge_curve,
                        &edge_interval,
                        SolverOperation::Minimize,
                        base.approx_tol_3d,
                        &CurveSolveOptions::default(),
                        SolutionRequested::Single,
                    )?;
                    if let Some(solution) = solutions.get(0) {
                        let width = solution.start.solution_value;
                        if width.is_finite() && width >= 0.0 && width + base.approx_tol_3d < asked {
                            super::note_narrow_rim_chamfer(width, asked);
                        }
                    }
                }
            }
        }
        Ok(())
    }

    /// A constant round of circular section, a curvature round or a chamfer (their sections on the
    /// same two offsets, #3465), whose ball's contact lies past a smooth far edge
    /// of a face beside it, all along its edge, rolls on the face beyond: that side's solver
    /// offset surface is replaced by one of the same offset (its sign following the faces'
    /// normals across the edge) on the face beyond's surface, owned by that face, in the solver
    /// and in its fillet geometries, so the rail is traced, classified and trimmed on the face it
    /// lies on. A lone round is decided in closed form, along a straight edge between faces each
    /// a plane or a circular cylinder parallel to it only ([`tangent_rollover_supports`]). So is
    /// a round of several along such an edge that no other round meets ([`Self::round_apart`];
    /// #18411: both rims of a pocket; #18830: the two sides of a slot beside a hole's seam,
    /// one rolling onto the wall the other stands on), its rollover not proved again after the trace
    /// ([`RolloverProof::ClosedForm`]) where each face it rolls onto is a plane or a cylinder
    /// parallel to the edge ([`Rollover::prismatic_beyond`]); any other round of several, such as one of a chain, from
    /// its ball's sections ([`rails_wholly_past`]). A rail that lies past the edge only partway
    /// is left to the rollover recovery after the trace (`ProcessRollOver`).
    ///
    /// # Errors
    /// Those of the topology queries, of the tangency test, of [`tangent_rollover_supports`] and
    /// of [`rails_wholly_past`].
    pub(super) fn roll_over_tangent_edges(&mut self, k: &Kernel) -> Result<()> {
        let lone = self.executive.solvers.len() == 1;
        let ids: Vec<FilletSolverId> = self
            .executive
            .solvers
            .iter()
            .filter_map(|object| match object {
                FilletObject::Solver(id) => Some(*id),
                _ => None,
            })
            .collect();
        // a session that builds the pieces of an edge split at a tangent seam marks its
        // solvers so, for the corners where the pieces meet
        // (`FilletSolver::seam_split`)
        let seam_split = self.executive.seam_split;
        for &id in &ids {
            self.objects.solver_mut(id)?.base_mut().seam_split = seam_split;
        }
        let ends = self.rounds_ends(&ids)?;
        self.objects.rolled_ends_unbuilt.clear();
        // each round's closed-form decision, made once on the faces as they are before any
        // round rolls (rolling changes a solver's offset surfaces, not the body): the round's
        // own where it is lone or apart, and for the others' apart test, where a decision
        // that is `None` (outside the sections it decides, or no inputs) or fails is taken
        // as a round that may roll anywhere. A round that is not apart rolls by its ball's
        // sections instead; on the faces the closed form decides (planes and cylinders
        // parallel to a straight edge) every section across the edge is the same, so for a
        // smooth far edge that spans the round's edge the sections find the contact on the
        // same side of it as the closed form's one section does. The closed form looks only at
        // far edges that span the round's edge and takes the first it rolls over; the
        // sections take the first smooth far edge with no span test, so a far edge split into
        // pieces along the round's edge (a seam cut in two) may be decided differently.
        let mut all_inputs: Vec<Option<Inputs>> = ids
            .iter()
            .map(|&id| self.rollover_inputs(id))
            .collect::<Result<_>>()?;
        // each edge's tangency, asked by every round's apart test of the faces beside it: worked
        // out once for all the rounds (the body does not change in this loop), not once a round
        // (a plate's face beside 408 rims has their 1632 edges: #6478)
        let mut tangency = Tangency::default();
        // a curvature round of a convex edge doesn't roll: the faces its rails would enclose on
        // the body reach past them, so it stays the refusal of a round too large for its faces
        for (own, &id) in all_inputs.iter_mut().zip(&ids) {
            if self.is_curvature_round(id)? {
                if let Some(inputs) = own {
                    let copy = tangency.concavity_copy(k, &*self.objects.target)?;
                    if !own_edge_concave(k, copy, inputs)? {
                        *own = None;
                    }
                }
            }
        }
        let mut own_decisions: Vec<Option<Result<Decision>>> = all_inputs
            .iter()
            .map(|own| {
                own.as_ref().map(|own| {
                    tangent_rollover_supports(
                        k,
                        &mut *self.objects.target,
                        own.edge,
                        own.faces,
                        own.offsets,
                        own.tangency,
                    )
                })
            })
            .collect();
        // a chamfer that no offsets from its round face hold keeps the flat between its two feet,
        // run on over that face where it is the shorter, or isn't rolled over it at all
        let mut flats: Vec<Option<CarriedFlat>> = vec![None; ids.len()];
        for (((own, decision), flat), &id) in all_inputs
            .iter()
            .zip(&mut own_decisions)
            .zip(&mut flats)
            .zip(&ids)
        {
            let asked = self.objects.solver(id)?.base().chamfer_asked_feet;
            let (Some(own), Some(asked), Some(Ok(Some(sides)))) = (own, asked, decision) else {
                continue;
            };
            if !own.chamfer {
                continue;
            }
            (*sides, *flat) = flat_past_round_sides(
                k,
                &mut *self.objects.target,
                (own.edge, own.faces),
                own.offsets,
                asked,
                *sides,
                own.tangency,
            )?;
        }
        for decision in &mut own_decisions {
            // only a cancellation or an unported step stops here, as `ignored` lets through;
            // any other failure is the round's own to report where it is decided
            if let Some(Err(error)) = decision.as_ref() {
                if error.is_unported_or_cancelled() {
                    if let Some(Err(error)) = decision.take() {
                        return Err(error);
                    }
                }
            }
        }
        let decided: Vec<Decision> = own_decisions
            .iter()
            .map(|d| match d {
                Some(Ok(sides)) => *sides,
                _ => None,
            })
            .collect();
        for (i, &id) in ids.iter().enumerate() {
            self.objects.solver_mut(id)?.base_mut().rollover_proof = RolloverProof::AfterTrace;
            let Some(inputs) = all_inputs.get(i).and_then(Option::as_ref) else {
                continue;
            };
            if inputs.rides {
                self.roll_onto_ride(k, id, inputs)?;
                continue;
            }
            let apart = if lone {
                Apart::No
            } else {
                self.round_apart(k, i, ends.as_deref(), &all_inputs, &decided, &mut tangency)?
            };
            let closed = if lone || apart != Apart::No {
                match own_decisions.get_mut(i).and_then(Option::take) {
                    Some(decision) => decision?,
                    None => {
                        return Err(defect(
                            "a round's own roll-over decision is not there: one is made for \
                             each round with inputs, and each is taken once",
                            SM_ERR,
                        ))
                    }
                }
            } else {
                None
            };
            // a round main leaves unrolled (its closed form rolls no side, or a straight
            // edge it does not decide) goes to its sections only by a sharp far edge; also
            // when the closed form rolls one side only across a same-surface split seam
            // (geometrically the same face as unsplit) while the other side is still unrolled
            // and has a sharp convex far edge (e.g. split floor + low wall), probe the
            // unrolled side for sharp-edge rollover alongside the split. A genuine smooth
            // rollover onto a different surface (such as a cylindrical boss) keeps its
            // closed-form decision so exceeding the opposite face's width stays a refusal.
            let partial_closed = closed.and_then(|r| match r {
                [Some(smooth), None] => Some((r, 0usize, 1usize, smooth)),
                [None, Some(smooth)] => Some((r, 1usize, 0usize, smooth)),
                _ => None,
            });
            let sharp_all = !self.executive.classify_only
                && !inputs.not_circular
                && (lone || apart != Apart::No)
                && match &closed {
                    Some(r) => r.iter().all(Option::is_none),
                    None => !edge_is_curved(k, &*self.objects.target, inputs.edge)?,
                }
                && sharp_far_edge(
                    k,
                    &*self.objects.target,
                    inputs,
                    &inputs.faces,
                    &mut tangency,
                )?;
            let sharp_partial = if !sharp_all
                && !self.executive.classify_only
                && !inputs.not_circular
                && (lone || apart != Apart::No)
            {
                if let Some((closed_r, smooth_rail, edge_rail, smooth)) = partial_closed {
                    let tol = self.objects.target.tolerance();
                    let same_surface_split = match inputs.faces.get(smooth_rail).copied() {
                        Some(smooth_face) => matches!(
                            (
                                support_of(&*self.objects.target, smooth_face)?,
                                support_of(&*self.objects.target, smooth.face)?,
                            ),
                            (Some(a), Some(b)) if same_analytic_support(a, b, tol)
                        ),
                        None => false,
                    };
                    if same_surface_split
                        && sharp_far_edge_on_rail(
                            k,
                            &*self.objects.target,
                            inputs,
                            edge_rail,
                            &mut tangency,
                        )?
                    {
                        Some((closed_r, edge_rail))
                    } else {
                        None
                    }
                } else {
                    None
                }
            } else {
                None
            };
            let sharp = sharp_all || sharp_partial.is_some();
            let look = if sharp && closed.is_some() {
                LookFor::EdgeOnly
            } else {
                LookFor::Any
            };
            let beside_rolled = match &closed {
                Some(r) if !self.executive.classify_only && !inputs.not_circular => {
                    self.onto_edge_beside_rolled(k, id, inputs, r, &mut tangency)?
                }
                _ => None,
            };
            // (tangency-labs/solidcraft#42206) a chamfer that adds material, rolled over a convex
            // crease between flat faces, keeps its own flat, carried on to the faces it rolls
            // onto: the offsets that put its feet there ([`carried_flat_offsets`])
            let mut flat = None;
            let mut rollovers = if let Some(rollovers) = beside_rolled {
                rollovers
            } else if let Some(rollovers) = closed.filter(|_| !sharp) {
                if inputs.chamfer {
                    flat = flats.get_mut(i).and_then(Option::take);
                    let mut creased = false;
                    for (rail, rollover) in rollovers.iter().enumerate() {
                        let Some(rollover) = rollover else {
                            continue;
                        };
                        let on = tangency.concavity_copy(k, &*self.objects.target)?;
                        creased |= adds_past_crease(k, on, inputs, rail, rollover)?;
                    }
                    if creased && flat.is_none() {
                        flat = ignored(carried_flat_offsets(
                            k,
                            &*self.objects.target,
                            inputs.edge,
                            inputs.faces,
                            inputs.offsets,
                            &rollovers,
                        ))?
                        .flatten();
                    }
                }
                // the section is every section only on a face beyond that is prismatic
                // along the edge too; elsewhere the rolled rails are proved after the trace
                // (a lone round's as on main)
                let exact = rollovers.iter().flatten().all(|r| r.prismatic_beyond);
                if lone || exact {
                    self.objects.solver_mut(id)?.base_mut().rollover_proof =
                        RolloverProof::ClosedForm;
                }
                // the other round's band on the face this one rolls onto is compared
                // with its rolled rail by the bands' check (#19242)
                rollovers
            } else if lone
                && (self.executive.classify_only
                    || (!sharp && !edge_is_curved(k, &*self.objects.target, inputs.edge)?))
            {
                [None, None]
            } else {
                // a round main leaves unrolled is probed on a copy: the probe's tests build edge
                // uses' UV trims
                let mut copy = if sharp {
                    Some(self.objects.target.clone_standing_for_self()?)
                } else {
                    None
                };
                let Some(solver) = self
                    .objects
                    .solvers
                    .get_mut(id.0 as usize)
                    .and_then(Option::as_mut)
                else {
                    return Err(defect(
                        "a rolling round's solver is not held by the session: it was \
                         read at the same id at the start of the step",
                        SM_ERR,
                    ));
                };
                let on: &mut Brep = match copy.as_mut() {
                    Some(copy) => copy,
                    None => &mut *self.objects.target,
                };
                // where the closed form decided, it rolls onto an edge only
                // (T-4583) a round of several whose rail lies past its face all along, over a
                // smooth edge onto a face that no face at an open end of its edge meets: noted
                // with the largest radius whose rail does not
                if !lone && look != LookFor::EdgeOnly {
                    if let Some(limit) = rolled_end_unbuilt(
                        k,
                        on,
                        solver,
                        inputs,
                        i,
                        ends.as_deref(),
                        &mut tangency,
                    )? {
                        self.objects.rolled_ends_unbuilt.push((id, limit));
                    }
                }
                // where another round of the blend runs on from this one's edge; none where
                // the caller asks for the sides there to roll over
                let joints = if self.objects.roll_over_at_joints {
                    Vec::new()
                } else {
                    shared_ends(ends.as_deref(), i)
                };
                let mut kept = false;
                let alone =
                    (lone || apart != Apart::No) && self.objects.past_walls != PastWalls::Withheld;
                let base_smooth = sharp_partial.map_or([None, None], |(r, _)| r);
                let (rolled, past_a_wall) = rails_wholly_past(
                    k,
                    on,
                    solver,
                    inputs,
                    &joints,
                    &mut kept,
                    look,
                    alone,
                    base_smooth,
                    self.objects.past_walls != PastWalls::Withheld,
                    &mut tangency,
                )?;
                self.objects.kept_a_side_at_a_joint |= kept;
                if past_a_wall {
                    self.objects.past_walls = PastWalls::Taken;
                }
                if let Some((closed_r, edge_rail)) = sharp_partial {
                    if rolled.get(edge_rail).is_some_and(Option::is_some) {
                        rolled
                    } else {
                        let exact = closed_r.iter().flatten().all(|r| r.prismatic_beyond);
                        if lone || exact {
                            self.objects.solver_mut(id)?.base_mut().rollover_proof =
                                RolloverProof::ClosedForm;
                        }
                        closed_r
                    }
                } else {
                    rolled
                }
            };
            if apart == Apart::No && rollovers.iter().all(Option::is_none) && ids.len() >= 3 {
                if let Some(pair) = ignored(crossed_contacts(
                    k,
                    self.objects.target,
                    inputs,
                    &all_inputs,
                ))?
                .flatten()
                {
                    let base = self.objects.solver_mut(id)?.base_mut();
                    base.crossed_seams = Some(pair.map(|r| r.edge));
                    base.rollover_proof = RolloverProof::AfterTrace;
                    rollovers = pair.map(Some);
                }
            }

            for (rail, rollover) in rollovers.into_iter().enumerate() {
                if let Some(rollover) = rollover {
                    self.roll_rail_over(k, id, rail, rollover)?;
                }
            }
            if let Some(flat) = flat {
                self.offset_rails_to(k, id, flat)?;
            }
        }
        Ok(())
    }

    /// Both sides of a round `id` whose closed form `closed` rolls one side over a smooth far
    /// edge and leaves the other: the other rolled onto a sharp far edge of its face, where the
    /// ball rests on that edge the whole length and is carried by both supports together
    /// ([`rails_wholly_past`]). A boss's foot beside its own seam and a slot is one (SolidCraft
    /// #41577): the ball rolls over the seam up the boss, and rests on the slot's edge. `None`
    /// where the closed form rolls no side or both, the smooth edge is no seam of one surface
    /// ([`rolls_over_own_seam`]), the other face has no such edge, or the ball is not carried so:
    /// the closed form's one side then rolls alone. The round is lone or apart from the others:
    /// only then has it a closed form.
    ///
    /// # Errors
    /// Those of [`rolls_over_own_seam`], [`sharp_far_edge`] and [`rails_wholly_past`], and of the
    /// body's copy.
    fn onto_edge_beside_rolled(
        &mut self,
        k: &Kernel,
        id: FilletSolverId,
        inputs: &Inputs,
        closed: &[Option<Rollover>; 2],
        tangency: &mut Tangency,
    ) -> Result<Option<[Option<Rollover>; 2]>> {
        let [first, second] = inputs.faces;
        let (own, rolled, other, side) = match closed {
            [Some(rolled), None] => (first, rolled, second, 1),
            [None, Some(rolled)] => (second, rolled, first, 0),
            _ => return Ok(None),
        };
        if !rolls_over_own_seam(&*self.objects.target, own, rolled)?
            || !sharp_far_edge(k, &*self.objects.target, inputs, &[other], tangency)?
        {
            return Ok(None);
        }
        // on a copy: the probe's tests build edge uses' UV trims
        let mut copy = self.objects.target.clone_standing_for_self()?;
        let Some(solver) = self
            .objects
            .solvers
            .get_mut(id.0 as usize)
            .and_then(Option::as_mut)
        else {
            return Err(defect(
                "a rolling round's solver is not held by the session: it was read at the same \
                 id at the start of the step",
                SM_ERR,
            ));
        };
        let alone = self.objects.past_walls != PastWalls::Withheld;
        let (rolled, past_a_wall) = rails_wholly_past(
            k,
            &mut copy,
            solver,
            inputs,
            &[],
            &mut false,
            LookFor::EdgeBesideRolled(side),
            alone,
            [None, None],
            // one side rolls over its seam already: never two sharp rims
            false,
            tangency,
        )?;
        let as_closed = rolled
            .iter()
            .zip(closed)
            .all(|(now, was)| match (now, was) {
                (Some(now), Some(was)) => !now.onto_edge && now.edge == was.edge,
                (Some(now), None) => now.onto_edge,
                (None, _) => false,
            });
        if !as_closed {
            return Ok(None);
        }
        if past_a_wall {
            self.objects.past_walls = PastWalls::Taken;
        }
        Ok(Some(rolled))
    }

    /// Whether the round `i` of a blend of several, of `ends` (each round's edge's vertices,
    /// [`Self::rounds_ends`]), is apart from the others: no other round's edge has a vertex on
    /// its edge, nor on a face beside it that has a smooth far edge T (one tangent to the face
    /// beyond within the round's tangency tolerance, a side it may roll off), unless the
    /// strips the rounds cut away are proved apart ([`separate_rounds`]) and one of the blend's
    /// rounds rolls off that face.
    /// On the face beyond T (one it may roll onto) another round's edge may have a vertex
    /// only where that round touches the face beyond as a face of its own, away from T:
    /// it has no vertex at T's ends, where this
    /// round's rolled rail ends, and `decided` (each round's closed-form decision,
    /// [`tangent_rollover_supports`]) shows it does not roll over T itself. Nothing of another
    /// round then lies at its ends or within its band on the face it may roll off. Another
    /// round's band on the face beyond is on a face both rounds' rails lie on, which the bands'
    /// check (`geometry_bands_clear_other_rails`) compares with this round's rolled rail.
    /// [`Apart::No`] where `ends` is `None`. `tangency` holds each edge's tangency test once
    /// made, for the other rounds' tests on the same body.
    ///
    /// # Errors
    /// Those of the topology queries and of the tangency test.
    fn round_apart(
        &mut self,
        k: &Kernel,
        i: usize,
        ends: Option<&[Vec<VertexId>]>,
        all_inputs: &[Option<Inputs>],
        decided: &[Decision],
        tangency: &mut Tangency,
    ) -> Result<Apart> {
        let Some(inputs) = all_inputs.get(i).and_then(Option::as_ref) else {
            return Ok(Apart::No);
        };
        let Some(ends) = ends else {
            return Ok(Apart::No);
        };
        let others: Vec<VertexId> = ends
            .iter()
            .enumerate()
            .filter(|&(j, _)| j != i)
            .flat_map(|(_, own)| own.iter().copied())
            .collect();
        let met = |vertices: &[VertexId]| vertices.iter().any(|v| others.contains(v));
        if ends.get(i).is_none_or(|own| met(own)) {
            return Ok(Apart::No);
        }
        let target = &mut *self.objects.target;
        for &face in &inputs.faces {
            // a tangency test that fails (an edge with no mate, as on a sheet) finds no
            // smooth edge, as in the sections' probe ([`sides_wholly_off`])
            for &(e, _) in
                smooth_edges(k, target, face, inputs.tangency, inputs.edge, tangency)?.iter()
            {
                if e == inputs.edge {
                    continue;
                }
                let t_ends: Vec<VertexId> = edge::vertices(target, e, None)?
                    .into_iter()
                    .flatten()
                    .collect();
                for f in edge::faces(target, e, None)? {
                    let on_face = face_vertices(target, f)?;
                    if f == face {
                        for (j, own) in ends.iter().enumerate() {
                            if j == i || !own.iter().any(|v| on_face.contains(v)) {
                                continue;
                            }
                            let own_decision = decided.get(i).copied().flatten();
                            // Where no round rolls off this face, all keep their sections.
                            if !all_inputs.iter().zip(decided).any(|(inputs, sides)| {
                                inputs
                                    .as_ref()
                                    .is_some_and(|inputs| rolls_off(inputs, *sides, face))
                            }) {
                                return Ok(Apart::No);
                            }
                            // Only retain a proved full-span rollover here. A seam split along
                            // the edge can require sections even between planes, so a round that
                            // doesn't roll has to stay clear of the smooth edge altogether.
                            if !rolls_off(inputs, own_decision, face) {
                                let gap = 2.0 * target.tolerance();
                                let strip =
                                    strip_of(k, target, face, (inputs, own_decision), tangency)?;
                                let clear = match strip {
                                    Some(strip) => strip.clear_of_edge(k, target, e, gap)?,
                                    None => false,
                                };
                                if !clear {
                                    return Ok(Apart::No);
                                }
                            }
                            let Some(other) = all_inputs.get(j).and_then(Option::as_ref) else {
                                return Ok(Apart::No);
                            };
                            let pair = [
                                (inputs, own_decision),
                                (other, decided.get(j).copied().flatten()),
                            ];
                            if !separate_rounds(k, target, face, pair, tangency)? {
                                return Ok(Apart::No);
                            }
                        }
                        continue;
                    }
                    for (j, own) in ends.iter().enumerate() {
                        if j == i || !own.iter().any(|v| on_face.contains(v)) {
                            continue;
                        }
                        let rolls_over_t = match decided.get(j).copied().flatten() {
                            Some(sides) => sides.iter().flatten().any(|r| r.edge == e),
                            None => true,
                        };
                        if rolls_over_t || own.iter().any(|v| t_ends.contains(v)) {
                            return Ok(Apart::No);
                        }
                    }
                }
            }
        }
        Ok(Apart::Clear)
    }

    /// The vertices of each solver's edge of `ids`, in order; `None` where a solver has no
    /// edge.
    ///
    /// # Errors
    /// Those of the topology queries.
    fn rounds_ends(&self, ids: &[FilletSolverId]) -> Result<Option<Vec<Vec<VertexId>>>> {
        let target = &*self.objects.target;
        let mut ends: Vec<Vec<VertexId>> = Vec::new();
        for &id in ids {
            let base = self.objects.solver(id)?.base();
            let Some(edge) = base
                .edgeuses
                .into_iter()
                .flatten()
                .next()
                .map(|u| eu1::edge(target, u))
                .transpose()?
                .flatten()
            else {
                return Ok(None);
            };
            ends.push(
                edge::vertices(target, edge, None)?
                    .into_iter()
                    .flatten()
                    .collect(),
            );
        }
        Ok(Some(ends))
    }

    /// Whether solver `id` makes a curvature round.
    fn is_curvature_round(&self, id: FilletSolverId) -> Result<bool> {
        let section = self.objects.solver(id)?.base().fsg.as_ref();
        Ok(section.is_some_and(|section| {
            section.fillet_surface_generator_type() == FilletSurfaceGeneratorType::BlendCurve
        }))
    }

    /// The edge, faces, offsets and tangency of solver `id` when it is a constant round of
    /// circular section, a curvature round's or a chamfer's linear one, with an edge use on each
    /// side, else `None`.
    pub(super) fn rollover_inputs(&self, id: FilletSolverId) -> Result<Option<Inputs>> {
        let object = self.objects.solver(id)?;
        let base = object.base();
        // a chamfer is the linear section between the feet of the same point, a fixed offset
        // from each face (`ChamferDefinition::offsets`), so it rolls over as a round does
        // (#3465); a curvature round's section runs between the same feet, and takes the tangent
        // and the curvature at each from the face the foot lies on
        let section = base
            .fsg
            .as_ref()
            .map(FilletSurfaceGenerator::fillet_surface_generator_type);
        let rolls = matches!(
            section,
            Some(
                FilletSurfaceGeneratorType::Circular
                    | FilletSurfaceGeneratorType::BlendCurve
                    | FilletSurfaceGeneratorType::Linear
            )
        );
        if !matches!(object, SolverObject::ConstantRadius(_)) || !rolls {
            return Ok(None);
        }
        let tangency = base.tangency_tolerance;
        let uses = base.edgeuses;
        let mut offsets = [0.0; 2];
        for (offset, rail) in offsets.iter_mut().zip(0..2) {
            *offset = base
                .surface(rail)?
                .ok_or_else(|| defect(SOLVER_OFFSETS, SM_ERR_NULL_POINTER))?
                .surface
                .offset_distance();
        }
        let target = &*self.objects.target;
        let [Some(u0), Some(u1)] = uses else {
            return Ok(None);
        };
        let Some(edge) = eu1::edge(target, u0)? else {
            return Ok(None);
        };
        let face_of = |u| -> Result<FaceId> {
            eu1::faceuse(target, u)?
                .map(|fu| eu1::faceuse_face(target, fu))
                .transpose()?
                .flatten()
                .ok_or_else(|| {
                    defect(
                        "an edge use a round's solver rolls on has no face: the solver is set \
                         up on the edge uses of the two faces it blends",
                        SM_ERR_NULL_POINTER,
                    )
                })
        };
        let faces = [face_of(u0)?, face_of(u1)?];
        Ok(Some(Inputs {
            edge,
            faces,
            offsets,
            tangency,
            not_circular: section != Some(FilletSurfaceGeneratorType::Circular),
            chamfer: section == Some(FilletSurfaceGeneratorType::Linear),
            seam_split: self.executive.seam_split,
            rides: self.objects.point_rides.iter().any(|r| r.edge == edge),
        }))
    }

    /// Solver `id`, of `inputs`, a piece that rides an edge up to a point
    /// ([`crate::blend::ride_to_point::PointRide`]): its rail on the face that closes rolls onto the
    /// edge's pipe, and the solver notes the ride.
    ///
    /// # Errors
    /// The refusal of a round whose rail leaves its face, where the edge has no pipe the ball
    /// can ride; those of the topology queries and the roll.
    fn roll_onto_ride(&mut self, k: &Kernel, id: FilletSolverId, inputs: &Inputs) -> Result<()> {
        let ride = self
            .objects
            .point_rides
            .iter()
            .find(|r| r.edge == inputs.edge)
            .copied()
            .ok_or_else(ride_refused)?;
        let beyond = edge::faces(self.objects.target, ride.side, None)?
            .into_iter()
            .find(|&f| f != ride.face);
        let rail = inputs.faces.iter().position(|&f| f == ride.face);
        let (Some(face), Some(rail)) = (beyond, rail) else {
            return Err(ride_refused());
        };
        let rollover = Rollover {
            edge: ride.side,
            face,
            opposite_normals: false,
            prismatic_beyond: false,
            onto_edge: true,
        };
        self.roll_rail_over(k, id, rail, rollover)?;
        self.objects.solver_mut(id)?.base_mut().point_ride = Some(ride);
        Ok(())
    }

    /// Solver `id`'s rail `rail` rolls on `rollover.face`: its offset surface there, in the
    /// solver and in its fillet geometries, of the same offset, its sign (and the solver's
    /// orientation on that side) following the faces' normals across the edge.
    fn roll_rail_over(
        &mut self,
        k: &Kernel,
        id: FilletSolverId,
        rail: usize,
        rollover: Rollover,
    ) -> Result<()> {
        let geoms = self.objects.solver(id)?.base().fillet_geoms();
        // a rail rolled onto an edge takes the support its trial carried, from the same inputs
        let (support, rollover, fan) = if rollover.onto_edge {
            let inputs = self.rollover_inputs(id)?.ok_or_else(|| {
                defect(
                    "a round rolled onto an edge has no roll-over inputs: its sections were \
                     solved from them",
                    SM_ERR,
                )
            })?;
            let (surface, fan, rolled, _) =
                onto_edge_roll(k, &*self.objects.target, &inputs, rail, rollover)?.ok_or_else(
                    || {
                        // a ride is asked for, not tried first
                        if inputs.rides {
                            ride_refused()
                        } else {
                            defect(
                                "a round rolled onto an edge has no support: its trial built one",
                                SM_ERR,
                            )
                        }
                    },
                )?;
            (surface, rolled, Some(fan))
        } else {
            let face_surface =
                crate::topology::face::p2::surface(self.objects.target, rollover.face)?
                    .ok_or_else(|| {
                        Failure::new(OP, BlendFailure::FaceHasNoSurface)
                            .with_status(SM_ERR_NULL_POINTER)
                            .at(EntityRef::Face(rollover.face))
                            .into_error()
                    })?
                    .clone_for_evaluation()?;
            (face_surface, rollover, None)
        };
        let solver = self.objects.solver_mut(id)?.base_mut();
        roll_solver_surface(k, solver, rail, &support, rollover, fan)?;
        let sign = if rollover.opposite_normals { -1.0 } else { 1.0 };
        for &g in &geoms {
            let Some(slot) = self.objects.pseudo.geom_mut(g)?.off_surfs.get_mut(rail) else {
                continue;
            };
            let Some(own) = slot.as_ref() else {
                continue;
            };
            let (distance, extends) = (
                own.surface.offset_distance() * sign,
                own.surface.allow_extension(),
            );
            let mut copy = OffsetSurface::new(
                k,
                distance,
                support.clone_for_evaluation()?,
                SurfaceId::Face(rollover.face),
                SS_UNKNOWN,
            )?;
            copy.surface.set_allow_extension(extends);
            *slot = Some(copy);
        }
        Ok(())
    }

    /// Solver `id`'s chamfer kept as its own flat ([`carried_flat_offsets`]): each rail's offset
    /// surface, in the solver and in its fillet geometries, replaced by one of `flat`'s offset on
    /// the same surface, and the solver's radii and chamfer definition set to match. It is marked
    /// kept as its own flat (`FilletSolver::chamfer_kept_flat`): the definition counts its
    /// setbacks from where the faces it runs on would cross, so no width is noted against them.
    ///
    /// # Errors
    /// A solver with no constant radii or no offset surface on a side (a defect: the rollover
    /// inputs come only from such a solver); those of the offset surfaces and of
    /// [`ChamferDefinition::of_offsets`].
    fn offset_rails_to(&mut self, k: &Kernel, id: FilletSolverId, flat: CarriedFlat) -> Result<()> {
        let CarriedFlat {
            offsets,
            into_wedge,
            wedge,
        } = flat;
        let offset_by = |own: &OffsetSurface, distance: f64| -> Result<OffsetSurface> {
            let mut surface = OffsetSurface::new(
                k,
                distance,
                own.base_surface().clone_for_evaluation()?,
                own.base_id,
                SS_UNKNOWN,
            )?;
            surface
                .surface
                .set_allow_extension(own.surface.allow_extension());
            Ok(surface)
        };
        let geoms = self.objects.solver(id)?.base().fillet_geoms();
        for (rail, distance) in offsets.into_iter().enumerate() {
            let solver = self.objects.solver_mut(id)?.base_mut();
            let own = solver
                .surface(rail)?
                .ok_or_else(|| defect(SOLVER_OFFSETS, SM_ERR_NULL_POINTER))?;
            let surface = offset_by(&own.surface, distance)?;
            let key = fresh_offset_key(solver)?;
            solver.set_surface(rail, Some(OffsetSurfaceSlot { key, surface }))?;
            for &g in &geoms {
                let Some(slot) = self.objects.pseudo.geom_mut(g)?.off_surfs.get_mut(rail) else {
                    continue;
                };
                if let Some(own) = slot.as_ref() {
                    *slot = Some(offset_by(own, distance)?);
                }
            }
        }
        let SolverObject::ConstantRadius(solver) = self.objects.solver_mut(id)? else {
            return Err(defect(
                "a chamfer kept as its flat past a crease has no constant offsets: its roll-over \
                 inputs are read only from a solver that has them",
                SM_ERR,
            ));
        };
        // the radii are lengths, each offset's sign the solver's orientation on its side; the
        // definition takes each offset positive towards the other face's foot
        let ([d0, d1], [o0, o1]) = (offsets, solver.solver.orientations);
        solver.fillet_radii = [d0 * o0, d1 * o1];
        solver.solver.chamfer = Some(ChamferDefinition::of_offsets(into_wedge, wedge)?);
        solver.solver.chamfer_kept_flat = true;
        Ok(())
    }
}

/// A key none of `solver`'s offset surfaces has had: a new surface object.
///
/// # Errors
/// [`SolidError::InvalidInput`] where the keys are exhausted.
fn fresh_offset_key(solver: &FilletSolver) -> Result<u64> {
    solver
        .surfaces
        .iter()
        .flatten()
        .chain(solver.detached.iter())
        .map(|s| s.key)
        .max()
        .unwrap_or(0)
        .checked_add(1)
        .ok_or_else(|| SolidError::invalid_input(OP, "offset identity exhausted"))
}

/// `solver`'s offset surface on side `rail` replaced by one of the same offset on `support`,
/// the surface of `rollover.face`, owned by that face (its sign, and the solver's orientation on
/// that side, turned where the faces' normals are opposite across the edge), and that face
/// noted as the one the rail rolls on, with the edge and its `fan` parameter for a roll onto an
/// edge.
fn roll_solver_surface(
    k: &Kernel,
    solver: &mut FilletSolver,
    rail: usize,
    support: &Surface,
    rollover: Rollover,
    fan: Option<FanParameter>,
) -> Result<()> {
    let sign = if rollover.opposite_normals { -1.0 } else { 1.0 };
    let old = solver
        .surface(rail)?
        .ok_or_else(|| defect(SOLVER_OFFSETS, SM_ERR_NULL_POINTER))?;
    let (distance, extends) = (
        old.surface.offset_distance() * sign,
        old.surface.surface.allow_extension(),
    );
    let key = fresh_offset_key(solver)?;
    let mut surface = OffsetSurface::new(
        k,
        distance,
        support.clone_for_evaluation()?,
        SurfaceId::Face(rollover.face),
        SS_UNKNOWN,
    )?;
    surface.surface.set_allow_extension(extends);
    solver.set_surface(rail, Some(OffsetSurfaceSlot { key, surface }))?;
    if let Some(slot) = solver.rolled_faces.get_mut(rail) {
        *slot = Some(rollover.face);
    }
    if let Some(slot) = solver.rolled_edges.get_mut(rail) {
        *slot = fan.map(|fan| RolledEdge {
            edge: rollover.edge,
            fan,
        });
    }
    if rollover.opposite_normals {
        if let Some(o) = solver.orientations.get_mut(rail) {
            *o *= -1.0;
        }
    }
    Ok(())
}

/// The ball's sections of `solver` at each of `ts` along `curve`, its filleted edge's curve
/// (each solved from the one before as its fallback guess), or `None` where one is not found
/// or is not the ball of radii `offsets` there ([`is_ball_at`], each rail's contact read past
/// its base's domain where `past_domain` says). With `walk` (a piece of an edge split at a
/// tangent seam), each section is walked from the one before ([`section_walked`]). With
/// `wrap_fallback`, a station where [`SeamDomain::Extended`] finds no valid ball is retried with
/// [`SeamDomain::Wrapped`].
#[allow(clippy::too_many_arguments)]
fn sections(
    k: &Kernel,
    target: &mut Brep,
    solver: &mut SolverObject,
    offsets: &[f64; 2],
    past_domain: [bool; 2],
    curve: &Curve,
    ts: &[f64],
    walk: bool,
    wrap_fallback: bool,
) -> Result<Option<Vec<TsectPnt>>> {
    let mut out: Vec<TsectPnt> = Vec::new();
    let mut previous_t: Option<f64> = None;
    for &t in ts {
        k.check_cancelled(OP)?;
        // On the trace's domain, extended past a closed surface's seam first, as on main: a
        // proposal that fires and is not accepted after the trace is refused (`RailLeavesFace`),
        // not left to the rollover recovery after the trace, and the acceptance
        // ([`rail_within_face`]) refuses a rolled rail that comes within the gap of a face across
        // its face's edges; solving extended first also keeps Newton-Raphson from wrapping a trial
        // step onto the far side of a closed cylinder when the true contact already lies inside the
        // extended domain. Where only sharp-edge rollovers are probed (`wrap_fallback`), falling
        // back to `SeamDomain::Wrapped` only when the extended solve finds no valid ball still
        // finds contacts more than a tenth of a turn past a seam near the foot. A piece of an edge
        // split at a tangent seam walks from the section before ([`section_walked`]); every other
        // round takes the solve as main does.
        let mut accepted = None;
        for seam in [
            Some(SeamDomain::Extended),
            wrap_fallback.then_some(SeamDomain::Wrapped),
        ]
        .into_iter()
        .flatten()
        {
            let solved = if walk {
                section_walked(
                    k,
                    target,
                    solver,
                    offsets,
                    curve,
                    t,
                    previous_t.zip(out.last()),
                    seam,
                )?
            } else {
                ball_section_at(k, target, solver, curve, t, out.last(), seam)?
            };
            if let Some(section) = solved {
                if is_ball_at(k, target, solver, offsets, past_domain, curve, t, &section)? {
                    accepted = Some(section);
                    break;
                }
            }
        }
        let Some(section) = accepted else {
            return Ok(None);
        };
        out.push(section);
        previous_t = Some(t);
    }
    Ok(Some(out))
}

/// Halvings of the step from one section to the next where the ball's centre leaves the
/// previous one's neighbourhood ([`section_walked`]).
const WALK_HALVINGS: u32 = 4;

/// The ball's section of `solver` at `t` along `curve`, solved from `previous` (the section at
/// the parameter before, as its guess). Where its centre stands farther from the previous
/// centre than the edge moved plus the ball's diameter, the solve has left the ball the walk
/// follows for another (a ball of the same radius touching the faces' extensions elsewhere in
/// the same plane, reached from the edge's point dropped on a face): the section is solved
/// again from the previous one's contacts alone ([`ball_section_from`]), then the step walked
/// in halves so, up to [`WALK_HALVINGS`] times, and the section reached that way is taken
/// where it stays near.
/// `None` where no section is solved, or none stays near the previous one: the walk never
/// takes a ball from elsewhere.
///
/// # Errors
/// Those of the solves and evaluations.
#[allow(clippy::too_many_arguments)]
fn section_walked(
    k: &Kernel,
    target: &mut Brep,
    solver: &mut SolverObject,
    offsets: &[f64; 2],
    curve: &Curve,
    t: f64,
    previous: Option<(f64, &TsectPnt)>,
    seam: SeamDomain,
) -> Result<Option<TsectPnt>> {
    let first = ball_section_at(k, target, solver, curve, t, previous.map(|(_, s)| s), seam)?;
    let Some((t0, start)) = previous else {
        return Ok(first);
    };
    let reach = 2.0 * offsets.iter().fold(0.0_f64, |m, o| m.max(o.abs()));
    let near = |k: &Kernel,
                solver: &mut SolverObject,
                from: &TsectPnt,
                from_t: f64,
                to: &TsectPnt,
                to_t: f64|
     -> Result<bool> {
        let a = crate::blend::fillet_solver::p2::eval_offset(
            k,
            solver.base_mut(),
            0,
            from.uv_pos(side_of(0)),
        )?;
        let b = crate::blend::fillet_solver::p2::eval_offset(
            k,
            solver.base_mut(),
            0,
            to.uv_pos(side_of(0)),
        )?;
        let moved = (curve.evaluate_point(k, to_t)? - curve.evaluate_point(k, from_t)?).length();
        let apart = (b - a).length();
        Ok(apart.is_finite() && apart <= moved + reach)
    };
    if let Some(section) = &first {
        if near(k, solver, start, t0, section, t)? {
            return Ok(first);
        }
    }
    // solved from the previous section's contacts alone: the solve from the edge's point
    // dropped on each face can converge on another ball in the same plane
    if let Some(section) = ball_section_from(k, target, solver, curve, t, start, seam)? {
        if near(k, solver, start, t0, &section, t)? {
            return Ok(Some(section));
        }
    }
    for halving in 1..=WALK_HALVINGS {
        let steps = 1_u32 << halving;
        let mut at = start.clone();
        let mut at_t = t0;
        let mut walked = true;
        for step in 1..=steps {
            let next_t = t0 + (t - t0) * f64::from(step) / f64::from(steps);
            let Some(next) = ball_section_from(k, target, solver, curve, next_t, &at, seam)? else {
                walked = false;
                break;
            };
            if !near(k, solver, &at, at_t, &next, next_t)? {
                walked = false;
                break;
            }
            at = next;
            at_t = next_t;
        }
        if walked {
            return Ok(Some(at));
        }
    }
    // no section near the one before: the ball the walk follows is not found there
    Ok(None)
}

/// Whether `section`, solved by `solver` at `t` along `curve` (its filleted edge's curve), is
/// the ball there: the two sides' offset points at its contacts (the ball's centre as each
/// side's offset gives it) agree, the centre lies on the plane through the edge's point square
/// to the edge, and each contact lies the ball's radius `|offsets[rail]|` from the centre, all
/// within the solver's fit tolerance (at least the body's). A solve can stop where the faces'
/// offsets, extended as the trace extends them, are no longer the offsets by the ball (a side
/// round about as wide as the ball, as on #2652's twisted disc); the section it returns then
/// misses the plane and the radius, and nothing is judged from it.
///
/// Each rail's contact is read as [`contact_at`] reads it, past its base's domain where
/// `past_domain` says.
///
/// # Errors
/// Those of the evaluations.
#[allow(clippy::too_many_arguments)]
pub(super) fn is_ball_at(
    k: &Kernel,
    target: &Brep,
    solver: &mut SolverObject,
    offsets: &[f64; 2],
    past_domain: [bool; 2],
    curve: &Curve,
    t: f64,
    section: &TsectPnt,
) -> Result<bool> {
    let pv = curve.evaluate(k, t, 1, true, false)?;
    let (Some(&point), Some(&tangent)) = (pv.first(), pv.get(1)) else {
        return Ok(false);
    };
    let length = tangent.length();
    if length.is_nan() || length <= EFF_ZERO {
        return Ok(false);
    }
    let normal = tangent.unitize()?;
    let tol = solver.base().approx_tol_3d.max(target.tolerance());
    if !tol.is_finite() {
        return Ok(false);
    }
    let mut centres = [Point3::default(); 2];
    for (rail, centre) in centres.iter_mut().enumerate() {
        let uv = section.uv_pos(side_of(rail));
        let Some(slot) = solver.base().surface(rail)? else {
            return Ok(false);
        };
        let contact = contact_at(
            k,
            &slot.surface.surface,
            uv,
            past_domain.get(rail) == Some(&true),
        )?;
        *centre = crate::blend::fillet_solver::p2::eval_offset(k, solver.base_mut(), rail, uv)?;
        let radius = offsets.get(rail).map_or(f64::NAN, |o| o.abs());
        let miss = ((*centre - contact).length() - radius).abs();
        if miss.is_nan() || miss > tol {
            return Ok(false);
        }
    }
    let [c0, c1] = centres;
    Ok((c0 - c1).length() <= tol && (c0 - point).dot(normal).abs() <= tol)
}

/// A rail's contact: its offset surface's base point at `uv`, read past the base's domain as
/// the offset is extended. Where the rail may roll onto a sharp far edge (`onto_edge`) every
/// way: a ball held past the sharp end of its face touches the base's extension there.
/// Otherwise only round a periodic direction (`OffsetSurface::is_periodic`), which the
/// extension wraps, so past the seam the base is itself; in any other direction `uv` is held to
/// the domain, so a contact past the surface's end is read at the end and a ball touching the
/// extension there misses it ([`is_ball_at`]). A closed surface whose seam is only C0 is not
/// periodic: the extension does not wrap it but runs on past the seam, as past an open end.
/// That extension is no face of the body: a round of a chain can touch an open round's
/// extension a hair past the smooth edge it ends at, where the next round of the chain crosses
/// back onto the round itself; rolled onto the face beyond, its rail would end at that round,
/// which the acceptance ([`rail_within_face`]) refuses, while the trace on the extension builds
/// it (#26014). A piece of an edge split at a tangent seam reads a plane's, cone's, sphere's or
/// torus's contact unclamped too ([`read_past`]), as does the probe of a round that meets no
/// other, on a side that may roll over a smooth edge (`sides_wholly_off`).
///
/// # Errors
/// Those of the domain and the evaluation.
pub(super) fn contact_at(
    k: &Kernel,
    offset: &crate::surface::offset_surface::OffsetSurface,
    uv: Point2,
    onto_edge: bool,
) -> Result<Point3> {
    let mut at = uv;
    if !onto_edge {
        let domain = offset.base_surface().natural_uv_domain_with_nurb(k)?;
        let [periodic_u, periodic_v] = offset.is_periodic();
        if periodic_u == 0 {
            at.x = at.x.max(domain.min().x).min(domain.max().x);
        }
        if periodic_v == 0 {
            at.y = at.y.max(domain.min().y).min(domain.max().y);
        }
    }
    offset.base_point_extending_for_call(k, at)
}

/// Whether an end section's contact `uv` on rail `rail`, rolled onto `face`, lies off the face
/// only by the turn of a tangent edge: a point of the face, as trimmed, lies within the ball's
/// radius times the tangent of the roll-over's angle budget (`inputs.tangency`), and the body's
/// tolerance ([`face_within`]). At an end of its edge the round ends on the
/// end face, which trims the rolled rail there; a face beyond turned from the face the round
/// rolls off by up to that angle puts the end contact that far past its own end (a leg's
/// strip and the loft beside it, a quarter of a degree apart, meeting the floor). So does an end
/// face that does not stand across a curved edge (#17221). The rail as
/// trimmed is proved on the face after the trace ([`rail_within_face`]).
///
/// # Errors
/// Those of the evaluation and the distance bound.
#[allow(clippy::too_many_arguments)]
fn end_contact_beside(
    k: &Kernel,
    target: &mut Brep,
    solver: &SolverObject,
    inputs: &Inputs,
    rail: usize,
    face: FaceId,
    uv: Point2,
) -> Result<bool> {
    let (Some(slot), Some(&offset)) = (solver.base().surface(rail)?, inputs.offsets.get(rail))
    else {
        return Ok(false);
    };
    let contact = slot.surface.surface.base_point_extending_for_call(k, uv)?;
    let want = offset.abs() * crate::math::det::tan(inputs.tangency) + target.tolerance();
    if !want.is_finite() {
        return Ok(false);
    }
    face_within(k, target, face, contact, want)
}

/// Whether a point of `face` (of the face as trimmed, not only of its surface) lies within
/// `want` of `p`. The certified lower bound of the distance over the surface's box
/// ([`crate::query::distance_bound::face_distance_lower_bound`]) only rejects: a contact over
/// a hole in the face, or past its trims, can bound zero there. A point is near only with a
/// witness on the face itself: the surface's foot from `p` within `want` of it and classified
/// in the face or on its boundary ([`point_on_face`]), or the nearest point of one of the
/// face's edges within `want`.
///
/// # Errors
/// Those of the bound, the lookups, the drop, the classification and the edge solves.
fn face_within(k: &Kernel, target: &mut Brep, face: FaceId, p: Point3, want: f64) -> Result<bool> {
    let lower = crate::query::distance_bound::face_distance_lower_bound(k, target, face, p, want)?;
    if lower.is_nan() || lower > want {
        return Ok(false);
    }
    if let Some(surface) = crate::topology::face::p2::surface(target, face)? {
        let surface = surface.clone_for_evaluation()?;
        let face_domain = crate::topology::face::p2::uv_domain(target, face)?;
        let domain = surface.natural_uv_domain_with_nurb(k)?;
        let tolerance = target.tolerance();
        if point_on_face(
            k,
            target,
            face,
            &surface,
            &face_domain,
            &domain,
            p,
            want,
            tolerance,
            false,
        )? {
            return Ok(true);
        }
    }
    for e in crate::topology::face::p4::edges(target, face, None, false, None)? {
        if crate::query::edge::closest_point(k, target, e, p)?.is_some_and(|c| c.distance <= want) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether `surface` continues past its box as itself, exactly: a plane, cone, sphere or torus
/// (definitions-and-certificates.md §6.4).
fn extends_as_itself(surface: &Surface) -> bool {
    matches!(
        surface.kind(),
        SurfaceKind::Plane(_)
            | SurfaceKind::Cone(_)
            | SurfaceKind::Sphere(_)
            | SurfaceKind::Torus(_)
    )
}

/// Where each rail's contact is read past its base's domain ([`contact_at`]): `past`, and for
/// a piece of an edge split at a tangent seam (`inputs.seam_split`) also a rail whose base is a
/// plane, cone, sphere or torus. That extension is the same surface widened, exactly
/// ([`Surface::continued`]; definitions-and-certificates.md §6.4), so a contact past its box
/// is a point of the surface, and whether it lies on the face is the face's classification: a
/// wall a sliver wide, the piece's rail past it all along the piece, rolls over so.
///
/// # Errors
/// Those of the solver's surface lookups.
fn read_past(solver: &SolverObject, inputs: &Inputs, past: [bool; 2]) -> Result<[bool; 2]> {
    let mut out = past;
    if !inputs.seam_split {
        return Ok(out);
    }
    for (rail, slot) in out.iter_mut().enumerate() {
        if let Some(s) = solver.base().surface(rail)? {
            *slot = *slot || extends_as_itself(s.surface.base_surface());
        }
    }
    Ok(out)
}

/// How `uv` on `face`'s surface classifies against the face, within `tolerance`: in it, on its
/// boundary, or off it (`Unknown` or `Nothing`).
pub(super) fn classify(
    k: &Kernel,
    target: &mut Brep,
    face: FaceId,
    uv: Point2,
    tolerance: f64,
) -> Result<PointClassType> {
    let mut class = PointClassification::<EntityRef>::new(tolerance);
    crate::query::face::p2::point_classify(
        k,
        target,
        face,
        uv,
        &mut class,
        crate::query::face::p2::PointClassifyOptions {
            src_zone_tol_3d: tolerance,
            do_boundary_intersections: true,
            use_uv_classification: true,
            ..crate::query::face::p2::PointClassifyOptions::default()
        },
    )?;
    Ok(class.point_class())
}

/// The section side of rail `rail` (0 the first).
pub(super) fn side_of(rail: usize) -> SrfIndex {
    if rail == 0 {
        SrfIndex::First
    } else {
        SrfIndex::Second
    }
}

/// Whether a point classified `class` lies off the face.
pub(super) fn off(class: PointClassType) -> bool {
    matches!(class, PointClassType::Unknown | PointClassType::Nothing)
}

/// A face's smooth edges, in its order, with what [`smooth_edges`] keeps of each one's test.
type SmoothEdges = Rc<[(EdgeId, bool)]>;

/// Each edge's tangency test ([`test_manifold_tangent_rollover`], probed) at a tangency
/// tolerance (its bits), kept for one pass of [`FilletSession::roll_over_tangent_edges`]: the
/// body does not change in that pass, while every round's tests ask it again of each edge of
/// the faces beside it (408 rims in one face: each of the face's 1632 edges, once a round, in
/// two tests: #6478).
///
/// With them, each face's edges ([`listed`]) and its smooth edges at a tolerance
/// ([`smooth_edges`]): a round beside a face of many edges reads the few the rail may roll over,
/// not all of them each round (#6478).
///
/// And one copy of the body for the concavity tests, which build edge uses' UV trims: a copy of
/// the whole body for each round made a plate's blend copy the plate once an edge.
#[derive(Default)]
struct Tangency {
    tests: BTreeMap<(EdgeId, u64), Option<(bool, bool)>>,
    edges: BTreeMap<FaceId, Rc<[EdgeId]>>,
    smooth: BTreeMap<(FaceId, u64), SmoothEdges>,
    copy: Option<Brep>,
}

impl Tangency {
    /// The pass's copy of `target` for the concavity tests, made at the first.
    ///
    /// # Errors
    /// Those of the geometry copies.
    fn concavity_copy(&mut self, k: &Kernel, target: &Brep) -> Result<&mut Brep> {
        if self.copy.is_none() {
            k.work_counters.add_rollover_body_copy();
        }
        copy_of(&mut self.copy, target)
    }
}

/// The edges of `face`, in its edge order, listed once in the pass and counted then
/// ([`Kernel`]'s `rollover_edge_visits`).
///
/// # Errors
/// Those of listing the face's edges.
fn listed(k: &Kernel, target: &Brep, face: FaceId, known: &mut Tangency) -> Result<Rc<[EdgeId]>> {
    if let Some(made) = known.edges.get(&face) {
        return Ok(Rc::clone(made));
    }
    let edges: Rc<[EdgeId]> = face_p4::edges(target, face, None, false, None)?.into();
    k.work_counters
        .add_rollover_edge_visits(u64::try_from(edges.len()).unwrap_or(u64::MAX));
    known.edges.insert(face, Rc::clone(&edges));
    Ok(edges)
}

/// The edges of `face`, in its edge order, whose probed tangency test at `tol` ([`tangency_of`])
/// finds the faces beside them meeting tangentially, each with the test's opposite-normals
/// answer: listed once in the pass, as the tests are kept for it. The round's `own` edge is
/// left out while no other round has asked for its test: no round rolls over its own edge, so a
/// test of it that fails is not this round's to report.
///
/// # Errors
/// Those of listing the face's edges; [`SolidError::Unported`] and a cancellation from the tests.
fn smooth_edges(
    k: &Kernel,
    target: &mut Brep,
    face: FaceId,
    tol: f64,
    own: EdgeId,
    known: &mut Tangency,
) -> Result<SmoothEdges> {
    let key = (face, tol.to_bits());
    if let Some(made) = known.smooth.get(&key) {
        return Ok(Rc::clone(made));
    }
    let mut made = Vec::new();
    let mut whole = true;
    for &e in listed(k, target, face, known)?.iter() {
        if e == own && !known.tests.contains_key(&(e, tol.to_bits())) {
            whole = false;
            continue;
        }
        if let Some((true, opposite)) = tangency_of(k, target, e, tol, known)? {
            made.push((e, opposite));
        }
    }
    let made: Rc<[(EdgeId, bool)]> = made.into();
    if whole {
        known.smooth.insert(key, Rc::clone(&made));
    }
    Ok(made)
}

/// The probed tangency test of `e` at `tol`, from `known` when it was made in this pass.
///
/// # Errors
/// [`SolidError::Unported`] and a cancellation from the test.
fn tangency_of(
    k: &Kernel,
    target: &mut Brep,
    e: EdgeId,
    tol: f64,
    known: &mut Tangency,
) -> Result<Option<(bool, bool)>> {
    let key = (e, tol.to_bits());
    if let Some(&made) = known.tests.get(&key) {
        return Ok(made);
    }
    let made = ignored(test_manifold_tangent_rollover(k, target, e, tol))?;
    known.tests.insert(key, made);
    Ok(made)
}

/// Not upstream (T-4583): whether a rail of a round of several lies past its face all along
/// the round's edge ([`sides_wholly_off`]), beyond a smooth far edge of that face, while it would
/// end at an open end of the round's edge (a vertex no other round's edge has, `ends` being each
/// round's edge's vertices and `i` this round's) where no face but the round's own two meets any
/// face beyond such an edge (shares an edge with it; a face beyond at the vertex itself counts as
/// met). A convex round only. Rolled onto the face beyond, or not, the round then has no face to
/// end on there: the faces that cut its end off do not reach the face its rail lies over (it
/// would have to roll on that face and back onto the face it rolled off past the vertex, which
/// is not built yet). Then the largest radius of the ball at which that rail does not lie past
/// its face all along the edge (by bisection on the ball's radius, [`LIMIT_BISECTIONS`] steps of
/// [`sides_wholly_off`]); `None` otherwise. The solver is as before after.
///
/// # Errors
/// Those of the topology queries; [`SolidError::Unported`] and a cancellation from the probes;
/// those of setting the ball's radius.
fn rolled_end_unbuilt(
    k: &Kernel,
    target: &mut Brep,
    solver: &mut SolverObject,
    inputs: &Inputs,
    i: usize,
    ends: Option<&[Vec<VertexId>]>,
    tangency: &mut Tangency,
) -> Result<Option<f64>> {
    let Some(ends) = ends else {
        return Ok(None);
    };
    if inputs.not_circular {
        return Ok(None);
    }
    let own = inputs.offsets.iter().fold(0.0_f64, |m, d| m.max(d.abs()));
    if own.partial_cmp(&0.0) != Some(std::cmp::Ordering::Greater) {
        return Ok(None);
    }
    let mut open_ends: Vec<(VertexId, Vec<FaceId>, Vec<FaceId>)> = Vec::new();
    for v in edge::vertices(target, inputs.edge, None)?
        .into_iter()
        .flatten()
    {
        let shared = ends
            .iter()
            .enumerate()
            .any(|(j, others)| j != i && others.contains(&v));
        if shared {
            continue;
        }
        let at_v = crate::topology::vertex::faces(target, v)?;
        let end_faces: Vec<FaceId> = at_v
            .iter()
            .copied()
            .filter(|f| !inputs.faces.contains(f))
            .collect();
        if !end_faces.is_empty() {
            open_ends.push((v, at_v, end_faces));
        }
    }
    if open_ends.is_empty() {
        return Ok(None);
    }
    // the sides whose face has a smooth far edge onto a face that no end face meets, found from
    // the topology before any section is solved
    let mut sides_unbuilt = [false; 2];
    for (rail, &face) in inputs.faces.iter().enumerate() {
        let mut beyond: Vec<FaceId> = Vec::new();
        for &(e, _) in smooth_edges(k, target, face, inputs.tangency, inputs.edge, tangency)?.iter()
        {
            if e == inputs.edge {
                continue;
            }
            beyond.extend(
                edge::faces(target, e, None)?
                    .into_iter()
                    .filter(|&f| f != face),
            );
        }
        if beyond.is_empty() {
            continue;
        }
        for (_, at_v, end_faces) in &open_ends {
            if beyond.iter().any(|f| at_v.contains(f)) {
                continue;
            }
            let mut meets = false;
            for &f in end_faces {
                for e in face_p4::edges(target, f, None, false, None)? {
                    if edge::faces(target, e, None)?
                        .iter()
                        .any(|g| beyond.contains(g))
                    {
                        meets = true;
                    }
                }
            }
            if !meets {
                if let Some(side) = sides_unbuilt.get_mut(rail) {
                    *side = true;
                }
            }
        }
    }
    if !sides_unbuilt.contains(&true) {
        return Ok(None);
    }
    // a convex round only: a concave one whose contact runs off over a sharp cliff is the cliff
    // overflow's (its test builds edge uses' UV trims: asked on the pass's copy)
    let copy = tangency.concavity_copy(k, target)?;
    if !edge_bounds_material(copy, inputs.edge)? || is_concave_edge(k, copy, inputs.edge)? {
        return Ok(None);
    }
    // a side so placed whose rail lies past its face all along the edge
    let saved = solver.base().clone();
    let off = ignored(sides_wholly_off(
        k,
        target,
        solver,
        inputs,
        LookFor::Any,
        false,
        tangency,
    ));
    *solver.base_mut() = saved.clone();
    let Some(Some(sides)) = off? else {
        return Ok(None);
    };
    let unbuilt = (0..2).find(|&rail| {
        sides_unbuilt.get(rail) == Some(&true) && sides.wholly_off.get(rail) == Some(&true)
    });
    let Some(rail) = unbuilt else {
        return Ok(None);
    };
    let mut lo = 0.0_f64;
    let mut hi = own;
    for _ in 0..LIMIT_BISECTIONS {
        let mid = 0.5 * (lo + hi);
        if !set_ball_radius(solver, mid)? {
            break;
        }
        let trial = Inputs {
            edge: inputs.edge,
            faces: inputs.faces,
            offsets: inputs.offsets.map(|d| d * (mid / own)),
            tangency: inputs.tangency,
            not_circular: inputs.not_circular,
            chamfer: inputs.chamfer,
            seam_split: inputs.seam_split,
            rides: inputs.rides,
        };
        let off = ignored(sides_wholly_off(
            k,
            target,
            solver,
            &trial,
            LookFor::Any,
            false,
            tangency,
        ));
        *solver.base_mut() = saved.clone();
        let rolls = matches!(off?, Some(Some(ref s)) if s.wholly_off.get(rail) == Some(&true));
        if rolls {
            hi = mid;
        } else {
            lo = mid;
        }
    }
    set_ball_radius(solver, own)?;
    *solver.base_mut() = saved;
    Ok(Some(lo))
}

/// The bisection steps of [`rolled_end_unbuilt`] on the ball's radius.
const LIMIT_BISECTIONS: usize = 40;

/// The faces `solver`'s ball rolls onto across a smooth far edge of the face on each side, the
/// whole length of its edge, or `None` on a side where it touches its own face.
///
/// The ball's section is solved at the ends of the edge and [`SAMPLES`] - 1 points between
/// ([`ball_section_at`], on the faces' surfaces extended as the trace extends them). A side
/// rolls over when its contact lies off its face (`inputs.faces`) at every one, and some edge of
/// that face, tangent to the face beyond within `inputs.tangency`
/// (`sm_TestManifoldTangentRollover`), has a face beyond that carries the ball at every one
/// ([`carried`]). The first such edge in the face's edge order is taken, of the sharp ones the
/// first whose ball does not reach over another of them ([`reaches_over_an_edge`]), or the first
/// where every one's does. Where both sides roll
/// over, the ball rolled on both faces beyond together must be carried too, or neither side
/// rolls, unless the one side was a ledge rolled off by a hair: then the other rolls alone.
/// Two sharp rims are also tried together where neither carries the ball on its own: both
/// contacts can lie past their original faces until the ball rests on both rims. A
/// side whose rail comes onto its own face at one of `joints` (the vertices of the edge another
/// round of the blend runs on from) does not roll over: its contact lies on its face past the
/// edge's sections ([`rail_starts_at_a_joint`]); `kept` is set where a side stays so. The ball is
/// solved only while a side with a tangent edge may still roll over (none where neither face has
/// one), a probe that fails finds no rollover ([`ignored`]), and the solver is as before after.
/// `alone` as in [`sides_wholly_off`]; the flag returned with the rolls says that a side rolls
/// over and the probe read past a face's end to find it ([`Sides`]), or that two sharp rims
/// carry the ball only together: a blend that fails after either is refused as it is without
/// ([`FilletSession::withhold_rolls_past_walls`]). `rims_together` is whether two rims may.
///
/// # Errors
/// [`SolidError::Unported`] and a cancellation from the probes; those of restoring the solver
/// after a trial.
#[allow(clippy::too_many_arguments)]
fn rails_wholly_past(
    k: &Kernel,
    target: &mut Brep,
    solver: &mut SolverObject,
    inputs: &Inputs,
    joints: &[VertexId],
    kept: &mut bool,
    look: LookFor,
    alone: bool,
    base_smooth: [Option<Rollover>; 2],
    rims_together: bool,
    tangency: &mut Tangency,
) -> Result<([Option<Rollover>; 2], bool)> {
    let none = [None, None];
    // the section solves set the solver's trace state: it is put back after the probe
    let saved = solver.base().clone();
    let probed = ignored(sides_wholly_off(
        k, target, solver, inputs, look, alone, tangency,
    ));
    *solver.base_mut() = saved.clone();
    let Some(Some(mut sides)) = probed? else {
        return Ok((none, false));
    };
    for (rail, (off_face, found)) in sides
        .wholly_off
        .iter_mut()
        .zip(&sides.candidates)
        .enumerate()
    {
        if *off_face {
            let starts = ignored(rail_starts_at_a_joint(
                k, target, solver, inputs, rail, found, joints,
            ));
            *solver.base_mut() = saved.clone();
            *off_face = starts? != Some(true);
            *kept |= !*off_face;
        }
    }
    // a trial rolling onto an edge runs on a copy: its classifications build edge uses' UV trims
    let mut copy: Option<Brep> = None;
    let mut out = none;
    // both sides carried in one trial already: the trial of the pair after is not run again
    let mut pair_carried = false;
    // When the closed form already rolled one rail smoothly across a split while we probe the
    // other rail for sharp-edge rollover, try the edge rollover paired with the smooth side's
    // decided piece first, then any intermediate coplanar split piece, then the original face
    // (rolling onto the sharp edge can pull the opposite contact slightly inward across a split).
    if look == LookFor::EdgeOnly && base_smooth.iter().any(Option::is_some) {
        for (rail, found) in sides.candidates.iter().enumerate() {
            if base_smooth.get(rail).is_some_and(Option::is_some)
                || sides.wholly_off.get(rail) != Some(&true)
            {
                continue;
            }
            let smooth_rail = 1 - rail;
            let Some(Some(smooth_decided)) = base_smooth.get(smooth_rail).copied() else {
                continue;
            };
            let mut smooth_choices: Vec<Option<Rollover>> = vec![Some(smooth_decided)];
            if let Some(&start_face) = inputs.faces.get(smooth_rail) {
                let on_copy = copy_of(&mut copy, target)?;
                let pieces =
                    same_support_pieces_with_entry(k, on_copy, start_face, inputs.tangency)?;
                for (piece, flip, entry) in pieces {
                    if piece == start_face || piece == smooth_decided.face {
                        continue;
                    }
                    if let Some(edge) = entry {
                        smooth_choices.push(Some(Rollover {
                            edge,
                            face: piece,
                            opposite_normals: flip,
                            prismatic_beyond: true,
                            onto_edge: false,
                        }));
                    }
                }
            }
            smooth_choices.push(None);
            'edge_loop: for &rollover in found {
                for &sr_choice in &smooth_choices {
                    let mut trial = none;
                    if let Some(s) = trial.get_mut(rail) {
                        *s = Some(rollover);
                    }
                    if let Some(s) = trial.get_mut(smooth_rail) {
                        *s = sr_choice;
                    }
                    let check_unrolled = sr_choice.is_none().then_some(smooth_rail);
                    let on = copy_of(&mut copy, target)?;
                    if carried_checking(k, on, solver, inputs, &sides, trial, true, check_unrolled)?
                    {
                        // a ball may lie on more than one edge of the face: on the end of a slot
                        // from beside it, and on the slot's far side, as well as on the side next
                        // to the round (#43680); skip any edge that reaches over another sharp
                        // edge without falling back to it (#41569)
                        if rollover.onto_edge
                            && reaches_over_an_edge(k, on, solver, inputs, &sides, trial, rail)?
                        {
                            continue 'edge_loop;
                        }
                        out = trial;
                        break 'edge_loop;
                    }
                }
            }
        }
        if out.iter().all(Option::is_none) {
            return Ok((base_smooth, false));
        }
        let past_a_wall = sides.past_a_wall && out.iter().any(Option::is_some);
        return Ok((out, past_a_wall));
    }
    for (rail, (slot, found)) in out.iter_mut().zip(&sides.candidates).enumerate() {
        if sides.wholly_off.get(rail) != Some(&true) {
            continue;
        }
        // the first edge that carries the ball, though it reaches over another edge there
        let mut reaches_over: Option<Rollover> = None;
        for &rollover in found {
            let mut trial = none;
            if let Some(side) = trial.get_mut(rail) {
                *side = Some(rollover);
            }
            let on: &mut Brep = if rollover.onto_edge {
                copy_of(&mut copy, target)?
            } else {
                &mut *target
            };
            if !carried(k, on, solver, inputs, &sides, trial, true)? {
                continue;
            }
            // a ball may lie on more than one edge of the face: on the end of a slot from beside
            // it, and on the slot's far side, as well as on the side next to the round (#43680)
            if rollover.onto_edge
                && reaches_over_an_edge(k, on, solver, inputs, &sides, trial, rail)?
            {
                reaches_over = reaches_over.or(Some(rollover));
                continue;
            }
            *slot = Some(rollover);
            break;
        }
        if slot.is_none() {
            *slot = reaches_over;
        }
    }
    // When only one side rolled onto a sharp edge and the unrolled side is split into coplanar
    // pieces, check whether the ball lands on one of those split pieces and promote it so the
    // solver rolls across the split seam (#41569).
    if out.iter().flatten().count() == 1 && out.iter().flatten().all(|r| r.onto_edge) {
        if let Some(other) = out.iter().position(Option::is_none) {
            if sides.has_split.get(other) == Some(&true) {
                if let BackOn::Split(rollover) = back_on_face(
                    k,
                    copy_of(&mut copy, target)?,
                    solver,
                    inputs,
                    &sides,
                    out,
                    other,
                )? {
                    if let Some(slot) = out.get_mut(other) {
                        *slot = Some(rollover);
                    }
                    pair_carried = true;
                }
            }
        }
    }
    // Neither sharp edge need carry the ball while the other contact stays on its face:
    // both contacts can lie past their faces until the ball rests on both edges together.
    // Try those pairs before leaving both sides unrolled. The same fan and section checks
    // apply, including the tangency margin for a ball carried on two edges.
    if rims_together && out.iter().all(Option::is_none) && sides.wholly_off.iter().all(|off| *off) {
        let [first, second] = &sides.candidates;
        for &a in first.iter().filter(|r| r.onto_edge) {
            for &b in second.iter().filter(|r| r.onto_edge) {
                k.check_cancelled(OP)?;
                let trial = [Some(a), Some(b)];
                let on = copy_of(&mut copy, target)?;
                if carried(k, on, solver, inputs, &sides, trial, true)? {
                    return Ok((trial, true));
                }
            }
        }
    }
    // a side whose trial failed with the other side on its own face, tried again with the other
    // side rolled as its trial found: past a tangent seam the ball's contact on one side moves
    // with the face the other side rolls on, so a side rolls over only with the other
    // ([`crate::blend::contact_crossings`] splits the edge where both contacts are on their
    // faces beyond). Only for such a piece (`inputs.seam_split`)
    if inputs.seam_split && out.iter().filter(|r| r.is_some()).count() == 1 {
        for rail in 0..2 {
            if out.get(rail).is_some_and(Option::is_some)
                || sides.wholly_off.get(rail) != Some(&true)
            {
                continue;
            }
            let Some(found) = sides.candidates.get(rail) else {
                continue;
            };
            for &rollover in found {
                let mut trial = out;
                if let Some(side) = trial.get_mut(rail) {
                    *side = Some(rollover);
                }
                let on: &mut Brep = if trial.iter().flatten().any(|r| r.onto_edge) {
                    copy_of(&mut copy, target)?
                } else {
                    &mut *target
                };
                if carried(k, on, solver, inputs, &sides, trial, true)? {
                    if let Some(slot) = out.get_mut(rail) {
                        *slot = Some(rollover);
                    }
                    pair_carried = trial.iter().all(Option::is_some);
                    break;
                }
            }
        }
    }
    if out.iter().all(Option::is_some) && !pair_carried {
        let on: &mut Brep = if out.iter().flatten().any(|r| r.onto_edge) {
            copy_of(&mut copy, target)?
        } else {
            &mut *target
        };
        if !carried(k, on, solver, inputs, &sides, out, true)? {
            // a side rolled onto a sharp edge beside the other side's whole face is not rolled
            // where, the other side on its own edge, the ball is back on that side's own face (or
            // on a coplanar split piece of it): a foot's round a little larger than its post is
            // high hangs past the post's top edge beside the whole floor, but resting on the rim
            // of a narrow ledge or slot the ball touches the post below its top. The other side
            // rolls alone (or smoothly onto the split piece). A coaxial ledge is asked below.
            let mut back = [BackOn::No; 2];
            for (rail, slot) in back.iter_mut().enumerate() {
                let (mut own, mut other) = (none, out);
                if let (Some(own), Some(other)) = (own.get_mut(rail), other.get_mut(rail)) {
                    *own = other.take();
                }
                if out.iter().flatten().all(|r| r.onto_edge)
                    && !rolls_off_coaxial_ledge(target, inputs, &own)?
                {
                    *slot = back_on_face(
                        k,
                        copy_of(&mut copy, target)?,
                        solver,
                        inputs,
                        &sides,
                        other,
                        rail,
                    )?;
                }
            }
            if back.iter().filter(|&&b| b != BackOn::No).count() == 1 {
                for (slot, back) in out.iter_mut().zip(back) {
                    match back {
                        BackOn::No => {}
                        BackOn::Own => *slot = None,
                        BackOn::Split(rollover) => *slot = Some(rollover),
                    }
                }
                return Ok((out, sides.past_a_wall));
            }
            // rolling the other side can bring the ball back over the ledge: a boss's foot
            // whose round touches the round of its top rests on the ledge, though beside the
            // boss's wall carried on it would hang past the rim (#39329). A ledge that is
            // rolled off only by the angle tolerance ([`rolls_off_coaxial_ledge`]) then is not,
            // and the other side rolls alone
            for rail in 0..2 {
                let (mut ledge, mut other) = (none, out);
                if let (Some(ledge), Some(other)) = (ledge.get_mut(rail), other.get_mut(rail)) {
                    *ledge = other.take();
                }
                if rolls_off_coaxial_ledge(target, inputs, &ledge)?
                    && !carried(
                        k,
                        copy_of(&mut copy, target)?,
                        solver,
                        inputs,
                        &sides,
                        ledge,
                        false,
                    )?
                {
                    let past_a_wall = sides.past_a_wall && other.iter().any(Option::is_some);
                    return Ok((other, past_a_wall));
                }
            }
            return Ok((none, false));
        }
    }
    let past_a_wall = sides.past_a_wall && out.iter().any(Option::is_some);
    Ok((out, past_a_wall))
}

/// The vertices of the edge of round `i` that another round's edge has too, `ends` being each
/// round's edge's vertices; none where `ends` is `None`.
fn shared_ends(ends: Option<&[Vec<VertexId>]>, i: usize) -> Vec<VertexId> {
    let ends = ends.unwrap_or_default();
    let shared = |v: &VertexId| {
        ends.iter()
            .enumerate()
            .any(|(j, other)| j != i && other.contains(v))
    };
    ends.get(i)
        .into_iter()
        .flatten()
        .copied()
        .filter(shared)
        .collect()
}

/// Whether rail `rail` of `solver`'s round comes onto its own face at a joint of the blend
/// (solidcraft#20018): across a smooth edge of `found` that ends at one of `joints`, at a ball
/// that touches that edge between its ends and the round's other face inside it. The ball then
/// touches both of the round's own faces there, and the round before it on the chain hands over
/// to it at that ball.
///
/// The sections square to the round's edge at its own points do not show it. Where the two
/// faces' rails do not run square across the edge (a chamfer's face beside a rounded one), the
/// ball in the section at the edge's end touches one face behind the end by a length in
/// proportion to its radius. On an edge shorter than that every section's contact lies before
/// the face begins, though the ball rolls onto the face past the edge's far end.
///
/// The solves set the solver's trace state, which the caller puts back.
///
/// # Errors
/// Those of the topology queries and the classification; a cancellation. A solve that fails is
/// tried from the next point along the edge.
fn rail_starts_at_a_joint(
    k: &Kernel,
    target: &mut Brep,
    solver: &mut SolverObject,
    inputs: &Inputs,
    rail: usize,
    found: &[Rollover],
    joints: &[VertexId],
) -> Result<bool> {
    let [first, second] = inputs.faces;
    let (own, other, other_rail) = if rail == 0 {
        (first, second, 1)
    } else {
        (second, first, 0)
    };
    let tolerance = target.tolerance();
    for rollover in found.iter().filter(|r| !r.onto_edge) {
        let at_joint = edge::vertices(target, rollover.edge, None)?
            .into_iter()
            .flatten()
            .any(|v| joints.contains(&v));
        if !at_joint {
            continue;
        }
        let mut side = None;
        for u in edge::edgeuses(target, rollover.edge, None, None)? {
            if eu1::face(target, u)? == Some(own) {
                side = Some(u);
                break;
            }
        }
        let Some(side) = side else {
            continue;
        };
        let ivl = edge::interval(target, rollover.edge)?;
        for step in 1..JOINT_STEPS {
            k.check_cancelled(OP)?;
            let guess = ivl.evaluate(f64::from(step) / f64::from(JOINT_STEPS));
            let mut ball = TsectPnt::new();
            let crossing = ignored(FilletSolver::rail_edgeuse_intersect(
                ops_of(solver),
                k,
                target,
                rail,
                side,
                guess,
                &mut ball,
            ))?
            .flatten();
            let Some(t) = crossing else {
                continue;
            };
            if t <= ivl.min() || t >= ivl.max() {
                continue;
            }
            let uv = ball.uv_pos(side_of(other_rail));
            if classify(k, target, other, uv, tolerance)? == PointClassType::Face {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// The equal steps of a joint's edge whose inner ends [`rail_starts_at_a_joint`] solves from, as
/// a rail's crossing with a side edge is solved (`calc_rail_x_edge`).
const JOINT_STEPS: u32 = 10;

/// Which rolls [`rails_wholly_past`] looks for.
#[derive(Clone, Copy, PartialEq, Eq)]
enum LookFor {
    /// Over a smooth far edge where the face has one, else onto a sharp one.
    Any,
    /// Onto a sharp far edge only: a lone round the closed form leaves unrolled
    /// ([`sharp_far_edge`]).
    EdgeOnly,
    /// Onto a sharp far edge only on this side (0 or 1), as [`Self::Any`] on the other, which
    /// the closed form rolls over a smooth far edge
    /// ([`FilletSession::onto_edge_beside_rolled`]).
    EdgeBesideRolled(usize),
}

impl LookFor {
    /// Whether section solves may fall back to [`SeamDomain::Wrapped`] when [`SeamDomain::Extended`]
    /// finds no valid ball: enabled when this probe only proposes sharp-edge rollovers (alone or
    /// beside an already-decided closed-form seam rollover), so contacts more than a tenth of a turn
    /// past a seam near the foot are still found without changing solves that succeed on the
    /// extended domain.
    fn allows_wrapped_seam_fallback(self) -> bool {
        matches!(self, Self::EdgeOnly | Self::EdgeBesideRolled(_))
    }
}

/// The sides of a round whose ball's contact lies off its face at every section, with each
/// side's candidate edges to roll over.
struct Sides {
    /// The filleted edge's curve.
    curve: Curve,
    /// The edge parameters of the sections.
    ts: Vec<f64>,
    /// Each side's edges of its face but the filleted one, tangent to the face beyond within
    /// the tangency tolerance, in the face's edge order.
    candidates: [Vec<Rollover>; 2],
    /// Whether each side's contact lies off its face at every section.
    wholly_off: [bool; 2],
    /// Which rolls were looked for.
    look: LookFor,
    /// Whether each side may roll onto a sharp far edge, so its contact is read past its
    /// base's domain ([`is_ball_at`]).
    onto: [bool; 2],
    /// Whether each side's face is split into multiple coplanar / same-support pieces.
    has_split: [bool; 2],
    /// A section is the ball only past a face's end: on a domain made to reach the rails, or
    /// with a contact read past the face's box.
    past_a_wall: bool,
}

/// Whether the non-tangent edge `e` is convex on its material side, so the round may roll onto it.
///
/// # Errors
/// Those of the concavity test.
fn convex_far_edge(k: &Kernel, target: &mut Brep, e: EdgeId) -> Result<bool> {
    Ok(edge_bounds_material(target, e)? && !is_concave_edge(k, target, e)?)
}

/// `copy`, made from `target` at its first use.
///
/// # Errors
/// Those of the geometry copies.
fn copy_of<'c>(copy: &'c mut Option<Brep>, target: &Brep) -> Result<&'c mut Brep> {
    match copy {
        Some(b) => Ok(b),
        slot @ None => Ok(slot.insert(target.clone_standing_for_self()?)),
    }
}

/// Whether the round's own edge is concave on its material side; only then may it roll onto an edge.
///
/// # Errors
/// Those of the concavity test.
fn own_edge_concave(k: &Kernel, target: &mut Brep, inputs: &Inputs) -> Result<bool> {
    Ok(edge_bounds_material(target, inputs.edge)? && is_concave_edge(k, target, inputs.edge)?)
}

/// Whether the chamfer of `inputs` adds material and `rollover` would roll its rail `rail` over a
/// convex crease between flat faces: its own edge is concave, its face on that side and the face
/// beyond are planes, their edge is convex, and they turn there by more than the body's
/// tolerance over the rail's offset (the ball's contact moves by that much as it rolls over).
///
/// A chamfer's flat runs through its two contacts on its own faces, the narrow one carried on
/// past its far edge. A ball rolled onto the face beyond keeps its offset from it, and its section
/// is another flat, set back less along the other face (tangency-labs/solidcraft#42206); the
/// chamfer is given the offsets of its own flat instead ([`carried_flat_offsets`]): past a convex
/// crease the face beyond bends into the material, and the flat, run on past its contact on the
/// face carried on, meets it a little way past the crease.
///
/// # Errors
/// Those of the surface lookups, the measure of the turn and the concavity tests.
fn adds_past_crease(
    k: &Kernel,
    target: &mut Brep,
    inputs: &Inputs,
    rail: usize,
    rollover: &Rollover,
) -> Result<bool> {
    let (Some(&face), Some(&offset)) = (inputs.faces.get(rail), inputs.offsets.get(rail)) else {
        return Ok(false);
    };
    for f in [face, rollover.face] {
        let surface = crate::topology::face::p2::surface(target, f)?;
        if !surface.is_some_and(|s| matches!(s.kind(), SurfaceKind::Plane(_))) {
            return Ok(false);
        }
    }
    let middle = edge::interval(target, rollover.edge)?.evaluate(0.5);
    let turn = manifold_turn_at(k, target, rollover.edge, middle)?;
    if crate::math::det::sin(turn) * offset.abs() <= target.tolerance() {
        return Ok(false);
    }
    Ok(own_edge_concave(k, target, inputs)? && convex_far_edge(k, target, rollover.edge)?)
}

/// The most connected split pieces of a single analytic support walked when looking for a sharp
/// far edge past a face split.
const MAX_SPLIT_PIECES: usize = 64;

/// Whether two analytic supports (`Plane` or `Cylinder`) lie on the same geometric surface within
/// `tol`.
fn same_analytic_support(a: Support, b: Support, tol: f64) -> bool {
    match (a, b) {
        (Support::Plane(o0, n0), Support::Plane(o1, n1)) => {
            n0.cross(n1).length() <= SAME_AXIS && (o1 - o0).dot(n0).abs() <= tol
        }
        (Support::Cylinder(o0, a0, r0), Support::Cylinder(o1, a1, r1)) => {
            a0.cross(a1).length() <= SAME_AXIS
                && (o1 - o0).cross(a0).length() <= tol
                && (r0 - r1).abs() <= tol
        }
        _ => false,
    }
}

/// `start` and every face it connects to across smooth edges that shares the same analytic support
/// (coplanar plane or coaxial equal-radius cylinder), each paired with whether its surface normal
/// is opposite `start`'s. Used when a face is split along its length so the round sees the far
/// edges of the whole surface, not only the piece beside the filleted edge.
fn same_support_pieces(
    k: &Kernel,
    target: &mut Brep,
    start: FaceId,
    tangency_tol_rad: f64,
) -> Result<Vec<(FaceId, bool)>> {
    Ok(
        same_support_pieces_with_entry(k, target, start, tangency_tol_rad)?
            .into_iter()
            .map(|(f, flip, _)| (f, flip))
            .collect(),
    )
}

/// Like [`same_support_pieces`], also carrying the smooth seam edge crossed to enter each piece
/// (`None` for `start`).
fn same_support_pieces_with_entry(
    k: &Kernel,
    target: &mut Brep,
    start: FaceId,
    tangency_tol_rad: f64,
) -> Result<Vec<(FaceId, bool, Option<EdgeId>)>> {
    let mut pieces: Vec<(FaceId, bool, Option<EdgeId>)> = vec![(start, false, None)];
    let Some(base) = support_of(target, start)? else {
        return Ok(pieces);
    };
    let tol = target.tolerance();
    let mut cursor = 0;
    while cursor < pieces.len() && pieces.len() < MAX_SPLIT_PIECES {
        let Some(&(face, flip, _)) = pieces.get(cursor) else {
            break;
        };
        cursor += 1;
        for e in face_p4::edges(target, face, None, false, None)? {
            let faces = edge::faces(target, e, None)?;
            let Some(&beyond) = faces.iter().find(|&&f| f != face) else {
                continue;
            };
            if pieces.iter().any(|&(f, _, _)| f == beyond) {
                continue;
            }
            let Some(other) = support_of(target, beyond)? else {
                continue;
            };
            if !same_analytic_support(base, other, tol) {
                continue;
            }
            let Some((true, opposite)) = ignored(test_manifold_tangent_rollover(
                k,
                target,
                e,
                tangency_tol_rad,
            ))?
            else {
                continue;
            };
            pieces.push((beyond, flip != opposite, Some(e)));
            if pieces.len() >= MAX_SPLIT_PIECES {
                break;
            }
        }
    }
    Ok(pieces)
}

/// Whether the straight path in the section plane at `t` on `curve` from the round's own edge
/// (`at`) out to `contact` crosses a sharp convex candidate edge strictly before `contact`
/// (e.g. a ball whose contact lands back on the floor on the far side of a slot). Edges lying
/// wholly in the section plane are ignored so end-cap boundaries do not trigger at the ends.
fn contact_crosses_sharp_edge(
    k: &Kernel,
    target: &Brep,
    curve: &Curve,
    t: f64,
    contact: Point3,
    candidates: &[Rollover],
    tol: f64,
) -> Result<bool> {
    let derivatives = curve.evaluate(k, t, 1, true, true)?;
    let (Some(&at), Some(&along)) = (derivatives.first(), derivatives.get(1)) else {
        return Ok(false);
    };
    let Ok(along) = along.unitize() else {
        return Ok(false);
    };
    let out = contact - at;
    let out = out - along * out.dot(along);
    let far = out.length();
    if !far.is_finite() || far <= tol {
        return Ok(false);
    }
    for r in candidates.iter().filter(|r| r.onto_edge) {
        let Some(edge_curve) = edge::evaluation_curve(target, r.edge)? else {
            continue;
        };
        let ivl = edge::interval(target, r.edge)?;
        let p0 = edge_curve.evaluate_point(k, ivl.min())?;
        let p1 = edge_curve.evaluate_point(k, ivl.max())?;
        if (p0 - at).dot(along).abs() <= tol && (p1 - at).dot(along).abs() <= tol {
            continue;
        }
        for p in curve_plane_crossings(k, &edge_curve, &ivl, at, along, tol)? {
            let to = p - at;
            if to.dot(out) > tol * far && to.length() < far - tol {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Whether `point` (a 3D contact on `start`'s surface) classifies off `piece` (another piece on
/// the same analytic support as `start`) within `tolerance`.
fn point_off_piece(
    k: &Kernel,
    target: &mut Brep,
    piece: FaceId,
    point: Point3,
    tolerance: f64,
) -> Result<bool> {
    let Some(surface) = crate::topology::face::p2::surface(target, piece)? else {
        return Ok(true);
    };
    let surface = surface.clone_for_evaluation()?;
    let domain = surface.natural_uv_domain_with_nurb(k)?;
    let dropped =
        surface.drop_point::<NoObject>(k, point, &domain, &DropPointOptions::default())?;
    if !dropped.success || dropped.gap > tolerance {
        return Ok(true);
    }
    Ok(off(classify(
        k,
        target,
        piece,
        dropped.result_uv,
        tolerance,
    )?))
}

/// Whether the smooth far edge that `rolled` rolls over from `own` is a seam: the face beyond lies
/// on the same plane or cylinder. There the ball touches what it would touch on one face not cut in
/// two, so the round must come out as it does there. Over an edge onto another surface it is another
/// round: the foot of a low step rolls on over the round at the step's top, and past the edge of the
/// step's floor it is cut off there, not rested on that edge (SolidCraft
/// `both_edges_of_a_low_step_are_rounded_where_the_rounds_meet`).
///
/// # Errors
/// Those of [`support_of`].
fn rolls_over_own_seam(target: &Brep, own: FaceId, rolled: &Rollover) -> Result<bool> {
    let near = target.tolerance();
    Ok(
        match (support_of(target, own)?, support_of(target, rolled.face)?) {
            (Some(Support::Plane(a, normal)), Some(Support::Plane(b, beyond))) => {
                normal.cross(beyond).length() <= SAME_AXIS && (b - a).dot(normal).abs() <= near
            }
            (Some(Support::Cylinder(a, axis, r)), Some(Support::Cylinder(b, beyond, s))) => {
                axis.cross(beyond).length() <= SAME_AXIS
                    && (b - a).cross(axis).length() <= near
                    && (r - s).abs() <= near
            }
            _ => false,
        },
    )
}

/// Whether one of `faces` (including any coplanar or same-cylinder pieces a face split left
/// joined smoothly to it) has a sharp convex far edge the round may roll onto: a non-tangent edge
/// with a face beyond, convex as seen from the round ([`convex_far_edge`]), for a concave round
/// only.
///
/// # Errors
/// Those of the topology queries and the tangency and convexity tests.
fn sharp_far_edge(
    k: &Kernel,
    target: &Brep,
    inputs: &Inputs,
    faces: &[FaceId],
    tangency: &mut Tangency,
) -> Result<bool> {
    for &face in faces {
        if let Some(rail) = inputs.faces.iter().position(|&f| f == face) {
            if sharp_far_edge_on_rail(k, target, inputs, rail, tangency)? {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Like [`sharp_far_edge`], restricted to the single side `rail` of `inputs`.
fn sharp_far_edge_on_rail(
    k: &Kernel,
    target: &Brep,
    inputs: &Inputs,
    rail: usize,
    tangency: &mut Tangency,
) -> Result<bool> {
    let Some(&face) = inputs.faces.get(rail) else {
        return Ok(false);
    };
    // its tests build edge uses' UV trims, which a round that does not roll leaves as they were:
    // asked on the pass's copy
    let target = tangency.concavity_copy(k, target)?;
    if !own_edge_concave(k, target, inputs)? {
        return Ok(false);
    }
    let pieces = same_support_pieces(k, target, face, inputs.tangency)?;
    for &(piece, _) in &pieces {
        for e in face_p4::edges(target, piece, None, false, None)? {
            if e == inputs.edge {
                continue;
            }
            let Some((tangent, _)) = ignored(test_manifold_tangent_rollover(
                k,
                target,
                e,
                inputs.tangency,
            ))?
            else {
                continue;
            };
            let has_beyond = edge::faces(target, e, None)?
                .iter()
                .any(|&f| !pieces.iter().any(|&(p, _)| p == f));
            if !tangent && has_beyond && convex_far_edge(k, target, e)? {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// [`rails_wholly_past`]'s first probe: each side's candidates, and whether its contact lies
/// off its face at every section; `None` where no side with a candidate has it so (or the edge
/// has no curve, or a section is not found or is not the ball there, [`is_ball_at`]). `alone`:
/// the round is the blend's only one, or meets no other ([`FilletSession::round_apart`]).
///
/// # Errors
/// Those of the section solves, the classifications and the topology queries.
fn sides_wholly_off(
    k: &Kernel,
    target: &mut Brep,
    solver: &mut SolverObject,
    inputs: &Inputs,
    look: LookFor,
    alone: bool,
    tangency: &mut Tangency,
) -> Result<Option<Sides>> {
    let Some(curve) = edge::evaluation_curve(target, inputs.edge)? else {
        return Ok(None);
    };
    let ivl = edge::interval(target, inputs.edge)?;
    let ts: Vec<f64> = (0..=SAMPLES)
        .map(|i| ivl.evaluate(f64::from(i) / f64::from(SAMPLES)))
        .collect();
    // the classifications of a side rolling onto an edge build edge uses' UV trims: on a copy
    let mut copy: Option<Brep> = None;
    // whether the round's own edge is concave, once asked: only then may it roll onto an edge
    let mut concave: Option<bool> = None;
    let mut candidates: [Vec<Rollover>; 2] = [Vec::new(), Vec::new()];
    let mut split_pieces: [Vec<(FaceId, bool)>; 2] = [Vec::new(), Vec::new()];
    for ((found, pieces_slot), &face) in candidates
        .iter_mut()
        .zip(&mut split_pieces)
        .zip(&inputs.faces)
    {
        // (#6478) a chamfer or a curvature round rolls over smooth edges only, and so does a convex
        // round: each reads just those
        let mut smooth_only = inputs.not_circular || concave == Some(false);
        let pieces = if smooth_only {
            vec![(face, false)]
        } else {
            let copy = tangency.concavity_copy(k, target)?;
            same_support_pieces(k, copy, face, inputs.tangency)?
        };
        pieces_slot.clone_from(&pieces);
        for &(piece_face, piece_flip) in &pieces {
            if smooth_only {
                break;
            }
            let edges = listed(k, target, piece_face, tangency)?;
            for &e in edges.iter() {
                if e == inputs.edge {
                    continue;
                }
                let Some((tangent, opposite_normals)) =
                    tangency_of(k, target, e, inputs.tangency, tangency)?
                else {
                    continue;
                };
                let Some(&beyond) = edge::faces(target, e, None)?
                    .iter()
                    .find(|&&f| f != piece_face)
                else {
                    continue;
                };
                if !tangent {
                    if pieces.iter().any(|&(p, _)| p == beyond) {
                        continue;
                    }
                    // the concavity tests build edge uses' UV trims: asked on the pass's copy
                    let copy = tangency.concavity_copy(k, target)?;
                    let own = match concave {
                        Some(c) => c,
                        None => *concave.insert(own_edge_concave(k, copy, inputs)?),
                    };
                    if !own {
                        smooth_only = true;
                        break;
                    }
                    if !convex_far_edge(k, copy, e)? {
                        continue;
                    }
                    if !found.iter().any(|r| r.onto_edge && r.edge == e) {
                        found.push(Rollover {
                            edge: e,
                            face: beyond,
                            opposite_normals: false,
                            prismatic_beyond: false,
                            onto_edge: true,
                        });
                    }
                    continue;
                }
                if beyond == face || found.iter().any(|r| !r.onto_edge && r.face == beyond) {
                    continue;
                }
                found.push(Rollover {
                    edge: e,
                    face: beyond,
                    opposite_normals: piece_flip != opposite_normals,
                    prismatic_beyond: false,
                    onto_edge: false,
                });
            }
        }
        if !smooth_only {
            continue;
        }
        found.clear();
        for &(e, opposite_normals) in
            smooth_edges(k, target, face, inputs.tangency, inputs.edge, tangency)?.iter()
        {
            if e == inputs.edge {
                continue;
            }
            let Some(&beyond) = edge::faces(target, e, None)?.iter().find(|&&f| f != face) else {
                continue;
            };
            found.push(Rollover {
                edge: e,
                face: beyond,
                opposite_normals,
                prismatic_beyond: false,
                onto_edge: false,
            });
        }
    }
    // where the round's own edge turns within the tangency, a piece of a split edge has smooth
    // edges that lead to its own other face: the edge's other pieces, and those of a face beyond.
    // Its two contacts lie on either side of that crease, so neither rolls onto the other's face
    let own_smooth = inputs.seam_split
        && tangency_of(k, target, inputs.edge, inputs.tangency, tangency)?
            .is_some_and(|(tangent, _)| tangent);
    let others = own_smooth.then_some([inputs.faces[1], inputs.faces[0]]);
    if let Some(others) = others {
        for (found, other) in candidates.iter_mut().zip(others) {
            found.retain(|r| r.onto_edge || r.face != other);
        }
    }
    let others = others.map_or([None; 2], |both| both.map(Some));
    // a face beyond a smooth far edge that is itself a sliver: the face across its own smooth
    // edges, after the faces next to the round's own. An edge split where its ball's contact
    // crosses a tangent seam ([`crate::blend::contact_crossings`]) has a piece whose contact
    // lies past both (a cone a sliver wide, then one piece of a loft held as two, the contact
    // on the other). Only such a piece (`inputs.seam_split`)
    if look != LookFor::EdgeOnly && inputs.seam_split {
        for ((found, &face), other) in candidates.iter_mut().zip(&inputs.faces).zip(others) {
            let first_hop: Vec<Rollover> = found.iter().copied().filter(|r| !r.onto_edge).collect();
            for hop in first_hop {
                for e in face_p4::edges(target, hop.face, None, false, None)? {
                    if e == hop.edge || e == inputs.edge {
                        continue;
                    }
                    let Some((tangent, opposite_normals)) = ignored(
                        test_manifold_tangent_rollover(k, target, e, inputs.tangency),
                    )?
                    else {
                        continue;
                    };
                    if !tangent {
                        continue;
                    }
                    let Some(&beyond) = edge::faces(target, e, None)?
                        .iter()
                        .find(|&&f| f != hop.face)
                    else {
                        continue;
                    };
                    if beyond == face
                        || Some(beyond) == other
                        || found.iter().any(|r| r.face == beyond)
                    {
                        continue;
                    }
                    found.push(Rollover {
                        edge: e,
                        face: beyond,
                        opposite_normals: hop.opposite_normals != opposite_normals,
                        prismatic_beyond: false,
                        onto_edge: false,
                    });
                }
            }
        }
    }
    // a face with a smooth far edge rolls over it; a sharp one is rolled onto only where it has none
    for (side, found) in candidates.iter_mut().enumerate() {
        if look == LookFor::EdgeOnly || look == LookFor::EdgeBesideRolled(side) {
            found.retain(|r| r.onto_edge);
        } else if found.iter().any(|r| !r.onto_edge) {
            found.retain(|r| !r.onto_edge);
        }
    }
    if candidates.iter().all(Vec::is_empty) {
        return Ok(None);
    }
    let tolerance = target.tolerance();
    // a side rolling onto an edge is classified on the copy, and the sections too where no side
    // rolls over a smooth edge: the classifications build edge uses' UV trims
    let onto = candidates
        .each_ref()
        .map(|found| found.iter().any(|r| r.onto_edge));
    let over_smooth = candidates.iter().flatten().any(|r| !r.onto_edge);
    if matches!(look, LookFor::EdgeOnly | LookFor::EdgeBesideRolled(_))
        && k.fixes.fillet_trace_reaches_rails
    {
        let on: &mut Brep = if over_smooth {
            &mut *target
        } else {
            copy_of(&mut copy, target)?
        };
        super::trace_reach::extend_trace_to_its_rails(k, on, solver)?;
    }
    // the ball's own sections, solved one at a time while a side with candidates may still
    // have its contact off its face at every one
    let mut wholly_off = candidates.each_ref().map(|found| !found.is_empty());
    let mut first_section: Option<TsectPnt> = None;
    let mut previous: Option<TsectPnt> = None;
    // a side of a round that meets no other that may roll over a smooth edge: where the default
    // domains (each half as far again past its own ends) hold no ball, they are made to reach
    // the round's rails, as for a roll onto an edge. A ball more than one and a half times as
    // large as a boss is high touches the boss's wall past that reach
    let mut may_reach = alone
        && k.fixes.fillet_trace_reaches_rails
        && candidates.iter().flatten().any(|r| !r.onto_edge);
    // whether a section is the ball only by reading past a face's end, as `alone` lets it
    let mut past_a_wall = false;
    let last = ts.len().saturating_sub(1);
    // a piece of an edge split at a tangent seam has no ball to be read on its own face where the
    // contact lies past the end of a face whose surface is not carried on ([`read_past`]): the
    // trials say whether it lies on the face beyond all along
    let mut left_to_the_trials = false;
    'stations: for (index, &t) in ts.iter().enumerate() {
        k.check_cancelled(OP)?;
        let on: &mut Brep = if over_smooth {
            &mut *target
        } else {
            copy_of(&mut copy, target)?
        };
        let boxed = read_past(solver, inputs, onto)?;
        let mut past = boxed;
        // a side of a round that meets no other (`alone`) that may roll over a smooth edge,
        // on a plane, cone, sphere or torus: its contact is read on that surface past its box,
        // exactly ([`extends_as_itself`]). A ball larger than a boss is high touches the
        // boss's wall above the wall's end; held to the box, no section there is the ball
        // and nothing is proposed. A round of a chain keeps the box (#26014, [`contact_at`])
        if alone {
            for (rail, (past, found)) in past.iter_mut().zip(&candidates).enumerate() {
                if found.iter().any(|r| !r.onto_edge) {
                    if let Some(s) = solver.base().surface(rail)? {
                        *past = *past || extends_as_itself(s.surface.base_surface());
                    }
                }
            }
        }
        // on the trace's domain, as in [`sections`]: solve on the extended domain first, and fall
        // back to wrapping across a closed periodic seam only when extended finds no valid ball.
        let wrap_fallback = look.allows_wrapped_seam_fallback();
        let section = loop {
            let mut accepted = None;
            for seam in [
                Some(SeamDomain::Extended),
                wrap_fallback.then_some(SeamDomain::Wrapped),
            ]
            .into_iter()
            .flatten()
            {
                let found = ball_section_at(k, on, solver, &curve, t, previous.as_ref(), seam)?;
                if let Some(found) = found {
                    if is_ball_at(k, on, solver, &inputs.offsets, past, &curve, t, &found)? {
                        past_a_wall = past_a_wall
                            || (past != boxed
                                && !is_ball_at(
                                    k,
                                    on,
                                    solver,
                                    &inputs.offsets,
                                    boxed,
                                    &curve,
                                    t,
                                    &found,
                                )?);
                        accepted = Some(found);
                        break;
                    }
                }
            }
            if let Some(found) = accepted {
                break found;
            }
            if !may_reach {
                if inputs.seam_split && over_smooth {
                    left_to_the_trials = true;
                    break 'stations;
                }
                return Ok(None);
            }
            may_reach = false;
            past_a_wall = true;
            super::trace_reach::extend_trace_to_its_rails(k, on, solver)?;
        };
        for (rail, (off_face, &face)) in wholly_off.iter_mut().zip(&inputs.faces).enumerate() {
            if *off_face {
                let on: &mut Brep = if onto.get(rail) == Some(&true) {
                    copy_of(&mut copy, target)?
                } else {
                    &mut *target
                };
                let uv = section.uv_pos(side_of(rail));
                let cl = classify(k, on, face, uv, tolerance)?;
                // an end's contact on the face's edge onto a face beyond: the edge split where
                // the contact crosses a tangent seam ([`crate::blend::contact_crossings`])
                let at_end = index == 0 || index == last;
                let on_far_edge = inputs.seam_split
                    && !off(cl)
                    && at_end
                    && end_on_far_edge(
                        k,
                        on,
                        solver,
                        inputs,
                        rail,
                        candidates.get(rail).map_or(&[][..], Vec::as_slice),
                        uv,
                    )?;
                // (#41919) at an end, a contact on another sharp edge of the face that every section
                // between the ends has off the face: a rib as high as the slot beside it ends level
                // with the slot, where the contact lies on the slot's end edge. The ball rests on
                // the rim there as it does all along
                let on_sharp_edge = at_end
                    && onto.get(rail) == Some(&true)
                    && matches!(cl, PointClassType::Edge | PointClassType::Vertex)
                    && end_on_sharp_edge(
                        k,
                        on,
                        solver,
                        inputs,
                        rail,
                        candidates.get(rail).map_or(&[][..], Vec::as_slice),
                        section.uv_pos(side_of(rail)),
                    )?;
                let mut is_off = off(cl) || on_far_edge || on_sharp_edge;
                // A contact that lands back on the same face on the far side of a slot still
                // crosses the slot's sharp convex rim strictly before the contact (#41569).
                if !is_off && onto.get(rail) == Some(&true) {
                    if let Some(slot) = solver.base().surface(rail)? {
                        let pt = slot.surface.surface.base_point_extending_for_call(k, uv)?;
                        if contact_crosses_sharp_edge(
                            k,
                            on,
                            &curve,
                            t,
                            pt,
                            candidates.get(rail).map_or(&[][..], Vec::as_slice),
                            tolerance,
                        )? {
                            is_off = true;
                        }
                    }
                }
                // When rolling onto a sharp edge across split pieces of the same surface, the
                // contact must lie off every piece of that surface too (not land on a split piece).
                if is_off && look == LookFor::EdgeOnly {
                    if let Some(pieces) = split_pieces.get(rail) {
                        if pieces.len() > 1 {
                            if let Some(slot) = solver.base().surface(rail)? {
                                let pt =
                                    slot.surface.surface.base_point_extending_for_call(k, uv)?;
                                for &(piece, _) in pieces.iter().skip(1) {
                                    if !point_off_piece(k, on, piece, pt, tolerance)? {
                                        is_off = false;
                                        break;
                                    }
                                }
                            }
                        }
                    }
                }
                *off_face = is_off;
            }
        }
        if wholly_off.iter().all(|&w| !w) {
            return Ok(None);
        }
        if index == 0 {
            first_section = Some(section.clone());
        }
        previous = Some(section);
    }
    if !left_to_the_trials {
        clear_rails_entering_face_past_ends(
            k,
            target,
            &mut copy,
            solver,
            inputs,
            &curve,
            ivl,
            onto,
            over_smooth,
            tolerance,
            first_section.as_ref(),
            previous.as_ref(),
            &mut wholly_off,
        )?;
    }
    if wholly_off.iter().all(|&w| !w) {
        return Ok(None);
    }
    let has_split = split_pieces.map(|p| p.len() > 1);
    Ok(Some(Sides {
        curve,
        ts,
        candidates,
        wholly_off,
        look,
        onto,
        has_split,
        past_a_wall,
    }))
}

/// Clears `wholly_off[rail]` for sharp-edge rollover candidates (`onto[rail] == true`, i.e.
/// concave rounds whose far edge is sharp) when a straight filleted edge's rail actually enters
/// its own face past an end vertex along the edge's line continuation (e.g. a concave fillet
/// ending on curved or oblique side edges whose rail span lies strictly past an end of `ivl`).
/// Smooth-edge rollovers (`!onto[rail]`) are never touched.
///
/// Probing stops at half of `trace_reach_along` (`max_along + 0.5 * radius`) so it covers
/// the side edges' actual backward excursion without overshooting into unrelated parts of a
/// face far beyond them. The probe does not read a face past its own end: an extension of a
/// face that ends at the blended edge is not that face, so it cannot show the rail staying on it.
///
/// # Errors
/// Those of the trace-reach setup, section solves, and point classifications.
fn clear_rails_entering_face_past_ends(
    k: &Kernel,
    target: &mut Brep,
    copy: &mut Option<Brep>,
    solver: &mut SolverObject,
    inputs: &Inputs,
    curve: &Curve,
    ivl: Extent1d,
    onto: [bool; 2],
    over_smooth: bool,
    tolerance: f64,
    first_section: Option<&TsectPnt>,
    last_section: Option<&TsectPnt>,
    wholly_off: &mut [bool; 2],
) -> Result<()> {
    const EXT_SAMPLES: u32 = SAMPLES * 2;
    let has_onto_off = |wo: &[bool; 2]| onto.iter().zip(wo.iter()).any(|(&o, &w)| o && w);
    if !has_onto_off(wholly_off) {
        return Ok(());
    }
    if solver.base().trace_reach_along <= 0.0 && k.fixes.fillet_trace_reaches_rails {
        let on = copy_of(copy, target)?;
        super::trace_reach::extend_trace_to_its_rails(k, on, solver)?;
    }
    let reach_along = solver.base().trace_reach_along;
    if !reach_along.is_finite() || reach_along <= 0.0 {
        return Ok(());
    }
    let p0 = curve.evaluate_point(k, ivl.min())?;
    let p1 = curve.evaluate_point(k, ivl.max())?;
    let chord = p1 - p0;
    let len = chord.length();
    if len <= tolerance
        || ignored(curve.is_line(k, LINE_SAMPLES, CURVE_TOL))?
            .flatten()
            .is_none()
    {
        return Ok(());
    }
    let Ok(dir) = chord.unitize() else {
        return Ok(());
    };
    let line = Curve::from(crate::curve::line::Line::infinite(p0, dir, 3, false));
    // The probe lies past the blended edge's end, so it must not read past a face's own end:
    // on a boss's foot beside a slot in a taller block, the boss ends at the edge's end while
    // the side goes on above the slot. Read on the boss's extension, the rail would look as if
    // it came back onto the side above the slot and the round would not rest on the slot's edge.
    let past = [false; 2];
    let probe_reach = 0.5 * reach_along;
    for (backward, seed) in [(true, first_section), (false, last_section)] {
        if !has_onto_off(wholly_off) {
            break;
        }
        let mut prev_ext = seed.cloned();
        for step in 1..=EXT_SAMPLES {
            k.check_cancelled(OP)?;
            let dist = probe_reach * (f64::from(step) / f64::from(EXT_SAMPLES));
            let s = if backward { -dist } else { len + dist };
            let on: &mut Brep = if over_smooth {
                &mut *target
            } else {
                copy_of(copy, target)?
            };
            let Some(section) = ball_section_at(
                k,
                on,
                solver,
                &line,
                s,
                prev_ext.as_ref(),
                SeamDomain::Extended,
            )?
            else {
                break;
            };
            if !is_ball_at(k, on, solver, &inputs.offsets, past, &line, s, &section)? {
                break;
            }
            for (rail, (off_face, &face)) in wholly_off.iter_mut().zip(&inputs.faces).enumerate() {
                if *off_face && onto.get(rail) == Some(&true) {
                    let on = copy_of(copy, target)?;
                    let cl = classify(k, on, face, section.uv_pos(side_of(rail)), tolerance)?;
                    if !off(cl) {
                        *off_face = false;
                    }
                }
            }
            prev_ext = Some(section);
            if !has_onto_off(wholly_off) {
                break;
            }
        }
    }
    Ok(())
}

/// Whether an end section's contact `uv` on rail `rail`, classified on its face, lies by its
/// face's edge onto the face beyond of one of `candidates` that rolls over a smooth edge: a
/// certified lower bound of its distance from that face is at most the ball's radius times the
/// tangent of the roll-over's angle budget (`inputs.tangency`), and the body's tolerance. An
/// edge split where its ball's contact crosses a tangent seam
/// ([`crate::blend::contact_crossings`]) has its end's contact on that seam, which bounds both
/// faces; the piece's contact is off its face everywhere else, and it rolls over whole. The
/// probe's ball is solved on the other side's face before that side rolls over, so it stands
/// off the seam by up to that turn; the trial after ([`carried`]) solves the ball with both
/// sides rolled and holds each contact to its face.
///
/// # Errors
/// Those of the evaluation and the distance bound.
fn end_on_far_edge(
    k: &Kernel,
    target: &mut Brep,
    solver: &SolverObject,
    inputs: &Inputs,
    rail: usize,
    candidates: &[Rollover],
    uv: Point2,
) -> Result<bool> {
    let (Some(slot), Some(&offset)) = (solver.base().surface(rail)?, inputs.offsets.get(rail))
    else {
        return Ok(false);
    };
    let contact = slot.surface.surface.base_point_extending_for_call(k, uv)?;
    let want = offset.abs() * crate::math::det::tan(inputs.tangency) + target.tolerance();
    if !want.is_finite() {
        return Ok(false);
    }
    for r in candidates.iter().filter(|r| !r.onto_edge) {
        if face_within(k, target, r.face, contact, want)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether the contact `uv` of the ball on rail `rail`, on its face's boundary at an end of the
/// round's edge, lies on one of the sharp far edges of `candidates` that does not start at the
/// round's own edge: on the face beyond it too, within the body's tolerance. A slot's end edge is
/// one. A boss's own seam is none, and nor is the side edge the round itself ends at, so a plain
/// foot asks for no further section (#41919).
///
/// # Errors
/// Those of the topology queries, the evaluation and the distance bound.
fn end_on_sharp_edge(
    k: &Kernel,
    target: &mut Brep,
    solver: &SolverObject,
    inputs: &Inputs,
    rail: usize,
    candidates: &[Rollover],
    uv: Point2,
) -> Result<bool> {
    let Some(slot) = solver.base().surface(rail)? else {
        return Ok(false);
    };
    let contact = slot.surface.surface.base_point_extending_for_call(k, uv)?;
    let own = edge::vertices(target, inputs.edge, None)?;
    for r in candidates.iter().filter(|r| r.onto_edge) {
        let at_own_end = edge::vertices(target, r.edge, None)?
            .iter()
            .flatten()
            .any(|v| own.iter().flatten().any(|o| o == v));
        if !at_own_end && face_within(k, target, r.face, contact, target.tolerance())? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether the faces beyond carry the ball rolled on them on the sides `rollovers` names, at
/// every one of `sides`'s sections: solved with each such side's offset surface on its face
/// beyond's surface (its sign following the normals across the edge), each such side's contact
/// lies on that face, and that face's offset by the ball does not fold there ([`offset_folds`]).
/// A trial that fails is not carried ([`ignored`]). The solver is as before after. `slight`:
/// whether a ball rolled onto one sharp edge, its other side not, may hang past the face by as
/// little as the angle tolerance, not the tangency tolerance, where the other side's contact is
/// not off its own face all along, or the edge is the rim of a flat ledge about a coaxial wall
/// ([`carried_rolled`]).
///
/// # Errors
/// [`SolidError::Unported`] and a cancellation from the trial; those of saving and restoring
/// the solver's offset surfaces.
fn carried(
    k: &Kernel,
    target: &mut Brep,
    solver: &mut SolverObject,
    inputs: &Inputs,
    sides: &Sides,
    rollovers: [Option<Rollover>; 2],
    slight: bool,
) -> Result<bool> {
    carried_checking(k, target, solver, inputs, sides, rollovers, slight, None)
}

#[allow(clippy::too_many_arguments)]
fn carried_checking(
    k: &Kernel,
    target: &mut Brep,
    solver: &mut SolverObject,
    inputs: &Inputs,
    sides: &Sides,
    rollovers: [Option<Rollover>; 2],
    slight: bool,
    check_unrolled: Option<usize>,
) -> Result<bool> {
    let saved = solver.base().offsets_data()?;
    let saved_rolled = solver.base().rolled_faces;
    let saved_edges = solver.base().rolled_edges;
    let trial = ignored(carried_rolled(
        k,
        target,
        solver,
        inputs,
        sides,
        rollovers,
        slight,
        check_unrolled,
    ));
    solver.base_mut().set_offsets_data(&saved)?;
    solver.base_mut().rolled_faces = saved_rolled;
    solver.base_mut().rolled_edges = saved_edges;
    Ok(trial?.unwrap_or(false))
}

/// Where a rail's contact lands once the opposite side rolls onto its sharp edge
/// ([`back_on_face`]).
#[derive(Clone, Copy, PartialEq, Eq)]
enum BackOn {
    /// Not back on the rail's own face or any coplanar split piece of it.
    No,
    /// Back on `inputs.faces[rail]` itself.
    Own,
    /// Back on a smooth same-support split piece beyond `inputs.faces[rail]`.
    Split(Rollover),
}

/// Whether the ball, the other side rolled onto its edge as `other` says, touches the own face of
/// rail `rail` (or a coplanar/same-support split piece of it) at every one of `sides`'s sections
/// ([`BackOn`]). A trial that fails is not back ([`ignored`]). The solver is as before after.
///
/// # Errors
/// [`SolidError::Unported`] and a cancellation from the trial; those of saving and restoring
/// the solver's offset surfaces.
fn back_on_face(
    k: &Kernel,
    target: &mut Brep,
    solver: &mut SolverObject,
    inputs: &Inputs,
    sides: &Sides,
    other: [Option<Rollover>; 2],
    rail: usize,
) -> Result<BackOn> {
    let saved = solver.base().offsets_data()?;
    let saved_rolled = solver.base().rolled_faces;
    let saved_edges = solver.base().rolled_edges;
    let trial = ignored((|| -> Result<BackOn> {
        if !carried_rolled(k, target, solver, inputs, sides, other, true, None)? {
            return Ok(BackOn::No);
        }
        // (`carried_rolled` leaves the solver rolled)
        let mut past = sides.onto;
        for (past, rollover) in past.iter_mut().zip(&other) {
            *past = *past || rollover.is_some();
        }
        let past = read_past(solver, inputs, past)?;
        let (Some(&face), Some(balls)) = (
            inputs.faces.get(rail),
            sections(
                k,
                target,
                solver,
                &inputs.offsets,
                past,
                &sides.curve,
                &sides.ts,
                inputs.seam_split,
                sides.look.allows_wrapped_seam_fallback(),
            )?,
        ) else {
            return Ok(BackOn::No);
        };
        let tolerance = target.tolerance();
        let mut on_own = true;
        for ball in &balls {
            let uv = ball.uv_pos(side_of(rail));
            if off(classify(k, target, face, uv, tolerance)?) {
                on_own = false;
                break;
            }
        }
        if on_own {
            return Ok(BackOn::Own);
        }
        // Also check coplanar/same-support split pieces of `face` so a split rib wall whose
        // upper piece holds the ball when the floor rolls onto a slot edge is recognised cleanly.
        let pieces = same_support_pieces_with_entry(k, target, face, inputs.tangency)?;
        if pieces.len() <= 1 {
            return Ok(BackOn::No);
        }
        let Some(slot) = solver.base().surface(rail)? else {
            return Ok(BackOn::No);
        };
        let mut pts = Vec::new();
        for ball in &balls {
            let uv = ball.uv_pos(side_of(rail));
            pts.push(slot.surface.surface.base_point_extending_for_call(k, uv)?);
        }
        for (piece, flip, entry) in pieces {
            let Some(edge) = entry else {
                continue;
            };
            if piece == face {
                continue;
            }
            let mut on_piece = true;
            for &pt in &pts {
                if point_off_piece(k, target, piece, pt, tolerance)? {
                    on_piece = false;
                    break;
                }
            }
            if on_piece {
                return Ok(BackOn::Split(Rollover {
                    edge,
                    face: piece,
                    opposite_normals: flip,
                    prismatic_beyond: true,
                    onto_edge: false,
                }));
            }
        }
        Ok(BackOn::No)
    })());
    solver.base_mut().set_offsets_data(&saved)?;
    solver.base_mut().rolled_faces = saved_rolled;
    solver.base_mut().rolled_edges = saved_edges;
    Ok(trial?.unwrap_or(BackOn::No))
}

/// Whether the ball that rail `rail` rolls onto an edge as `trial` says ([`carried`]) reaches over
/// another sharp edge the rail may roll onto: in the plane across the round's own edge at one of
/// `sides`'s sections between the ends, that other edge lies on the way from the round's edge out to
/// the ball's contact, nearer by more than the body's tolerance. The face ends there, before the
/// edge of `trial` (tangency-labs/solidcraft#43680). It is asked in the section and not whether the
/// other edge lies in the ball: a ball held by the near side of a narrow slot may hold the far side
/// too, and one large enough to lie on the far side clears the near one. `false` where the trial
/// fails ([`ignored`]). The solver is as before after.
///
/// # Errors
/// [`SolidError::Unported`] and a cancellation from the trial; those of saving and restoring
/// the solver's offset surfaces.
fn reaches_over_an_edge(
    k: &Kernel,
    target: &mut Brep,
    solver: &mut SolverObject,
    inputs: &Inputs,
    sides: &Sides,
    trial: [Option<Rollover>; 2],
    rail: usize,
) -> Result<bool> {
    let taken = trial.get(rail).copied().flatten().map(|r| r.edge);
    let others: Vec<EdgeId> = sides
        .candidates
        .get(rail)
        .into_iter()
        .flatten()
        .filter(|r| r.onto_edge && Some(r.edge) != taken)
        .map(|r| r.edge)
        .collect();
    if others.is_empty() {
        return Ok(false);
    }
    let saved = solver.base().offsets_data()?;
    let saved_rolled = solver.base().rolled_faces;
    let saved_edges = solver.base().rolled_edges;
    let reaches = ignored((|| {
        if !carried_rolled(k, target, solver, inputs, sides, trial, true, None)? {
            return Ok(false);
        }
        // (`carried_rolled` leaves the solver rolled)
        let mut past = sides.onto;
        for (past, rollover) in past.iter_mut().zip(&trial) {
            *past = *past || rollover.is_some();
        }
        let past = read_past(solver, inputs, past)?;
        let Some(balls) = sections(
            k,
            target,
            solver,
            &inputs.offsets,
            past,
            &sides.curve,
            &sides.ts,
            inputs.seam_split,
            sides.look.allows_wrapped_seam_fallback(),
        )?
        else {
            return Ok(false);
        };
        let Some(slot) = solver.base().surface(rail)? else {
            return Ok(false);
        };
        let tolerance = target.tolerance();
        // each section's point on the round's edge, that edge's direction there, and the way out
        // to the contact in the section's plane
        let mut ways: Vec<(Point3, Vec3, Vec3)> = Vec::new();
        let mut reach = Extent3d::new();
        let last = balls.len().saturating_sub(1);
        for (index, (ball, &t)) in balls.iter().zip(&sides.ts).enumerate() {
            // at an end the face's own end may lie in the plane, corners and all
            if index == 0 || index == last {
                continue;
            }
            let derivatives = sides.curve.evaluate(k, t, 1, true, true)?;
            let (Some(&at), Some(&along)) = (derivatives.first(), derivatives.get(1)) else {
                continue;
            };
            let along = along.unitize()?;
            let uv = ball.uv_pos(side_of(rail));
            let contact = slot.surface.surface.base_point_extending_for_call(k, uv)?;
            let out = contact - at;
            let out = out - along * out.dot(along);
            if out.length() <= tolerance {
                continue;
            }
            reach.add_point(at);
            reach.add_point(at + out);
            ways.push((at, along, out));
        }
        // an edge nearer than the contact lies no farther from the round's edge than it
        let widest = ways
            .iter()
            .map(|(_, _, out)| out.length())
            .fold(0.0, f64::max);
        reach.expand_absolute(widest);
        for other in others {
            if reach.are_disjoint(&edge_bounding_box(k, target, other, false)?, 0.0) {
                continue;
            }
            let Some(curve) = edge::evaluation_curve(target, other)? else {
                continue;
            };
            let ivl = edge::interval(target, other)?;
            for &(at, along, out) in &ways {
                k.check_cancelled(OP)?;
                let far = out.length();
                for p in curve_plane_crossings(k, &curve, &ivl, at, along, tolerance)? {
                    let to = p - at;
                    // on the contact's side of the round's edge
                    if to.dot(out) > tolerance * far && to.length() < far - tolerance {
                        return Ok(true);
                    }
                }
            }
        }
        Ok(false)
    })());
    solver.base_mut().set_offsets_data(&saved)?;
    solver.base_mut().rolled_faces = saved_rolled;
    solver.base_mut().rolled_edges = saved_edges;
    Ok(reaches?.unwrap_or(false))
}

/// The support a rail rolls onto an edge on, with the rollover it takes (its sign from the
/// support's offset), or `None` where the edge's pipe has none ([`edge_pipe_support`]).
///
/// # Errors
/// Those of [`edge_pipe_support`].
fn onto_edge_roll(
    k: &Kernel,
    target: &Brep,
    inputs: &Inputs,
    rail: usize,
    rollover: Rollover,
) -> Result<Option<(Surface, FanParameter, Rollover, bool)>> {
    let Some(support) = edge_pipe_support(k, target, inputs, rail, rollover)? else {
        return Ok(None);
    };
    let Some(&offset) = inputs.offsets.get(rail) else {
        return Ok(None);
    };
    let opposite_normals = support.offset * offset < 0.0;
    let swept = support.swept();
    Ok(Some((
        support.surface,
        support.fan,
        Rollover {
            opposite_normals,
            ..rollover
        },
        swept,
    )))
}

/// The pipe about `rollover.edge` as `rail`'s support, rolled off `inputs.faces[rail]` onto
/// `rollover.face` ([`edge_pipe_between`]).
///
/// # Errors
/// Those of [`edge_pipe_between`].
fn edge_pipe_support(
    k: &Kernel,
    target: &Brep,
    inputs: &Inputs,
    rail: usize,
    rollover: Rollover,
) -> Result<Option<EdgeSupport>> {
    let Some(&offset) = inputs.offsets.get(rail) else {
        return Ok(None);
    };
    let Some(&rolled_off) = edge::faces(target, rollover.edge, None)?
        .iter()
        .find(|&&f| f != rollover.face)
    else {
        return Ok(None);
    };
    // proved at the edge's first use, whichever side that lies on, as before rides (#16948) had
    // the proof at the void's side: this roll and what it leaves to other constructions stay
    let (proved_at, reach) = if inputs.rides {
        let at = crate::blend::edge_support::void_edgeuse(target, rollover.edge, rolled_off)?;
        (at, FanReach::PastNormals)
    } else {
        let at = crate::topology::edgeuse::p1::primary_edgeuse(target, rollover.edge)?;
        (at, FanReach::Normals)
    };
    let Some(proved_at) = proved_at else {
        return Ok(None);
    };
    edge_pipe_between(
        k,
        target,
        rollover.edge,
        [rolled_off, rollover.face],
        offset.abs(),
        proved_at,
        reach,
    )
}

/// Whether the direction `to` lies in the fan between the unit normals `n0` and `n1`, at least
/// `margins` radians from them, within the greater of the two.
///
/// # Errors
/// Those of the unit direction of `to` (a zero vector).
fn in_fan(to: Vec3, n0: Vec3, n1: Vec3, margins: [f64; 2]) -> Result<bool> {
    let [m0, m1] = margins;
    let d = to.unitize()?;
    let angle = |a: Vec3, b: Vec3| crate::math::det::acos(a.dot(b).clamp(-1.0, 1.0));
    let (a0, a1, a01) = (angle(d, n0), angle(d, n1), angle(n0, n1));
    Ok(a0 >= m0 && a1 >= m1 && (a0 + a1 - a01).abs() <= m0.max(m1))
}

/// Whether a side of `rollovers` rolls onto the circular rim of a flat ledge square to the
/// rim's axis, the other face of the filleted edge a circular cylinder about that axis: a
/// boss's foot on a disc, a whole turn or an arc of one.
///
/// # Errors
/// Those of the topology queries.
fn rolls_off_coaxial_ledge(
    target: &Brep,
    inputs: &Inputs,
    rollovers: &[Option<Rollover>; 2],
) -> Result<bool> {
    let [first, second] = inputs.faces;
    for (rollover, (ledge, wall)) in rollovers.iter().zip([(first, second), (second, first)]) {
        let Some(rollover) = rollover.filter(|r| r.onto_edge) else {
            continue;
        };
        let Some(rim) = edge::evaluation_curve(target, rollover.edge)? else {
            continue;
        };
        let Some((centre, axis, _)) = circle_of(&rim) else {
            continue;
        };
        let (Some(Support::Plane(_, normal)), Some(Support::Cylinder(origin, wall_axis, _))) =
            (support_of(target, ledge)?, support_of(target, wall)?)
        else {
            continue;
        };
        if normal.cross(axis).length() <= SAME_AXIS
            && wall_axis.cross(axis).length() <= SAME_AXIS
            && (origin - centre).cross(axis).length() <= target.tolerance()
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// [`carried`]'s trial, which leaves the solver rolled on the faces beyond. A face beyond
/// without a surface carries nothing; one whose offset by the ball is not proved regular and
/// not inside out over the face ([`offset_proved_regular`]) neither.
///
/// # Errors
/// Those of the rolls, the section solves, the classifications, the evaluations and
/// [`offset_folds`].
#[allow(clippy::too_many_arguments)]
fn carried_rolled(
    k: &Kernel,
    target: &mut Brep,
    solver: &mut SolverObject,
    inputs: &Inputs,
    sides: &Sides,
    rollovers: [Option<Rollover>; 2],
    slight: bool,
    check_unrolled: Option<usize>,
) -> Result<bool> {
    // each rolled side's fan, for an edge the ball rolls onto
    let mut fans: [Option<RolledFan>; 2] = [None, None];
    let mut rollovers = rollovers;
    for (rail, rollover) in rollovers.iter_mut().enumerate() {
        let Some(rollover) = rollover else {
            continue;
        };
        if rollover.onto_edge {
            let Some((surface, axis, rolled, swept)) =
                onto_edge_roll(k, target, inputs, rail, *rollover)?
            else {
                return Ok(false);
            };
            *rollover = rolled;
            roll_solver_surface(k, solver.base_mut(), rail, &surface, *rollover, Some(axis))?;
            let domain = surface.natural_uv_domain_with_nurb(k)?;
            let (lo, hi) = match axis {
                FanParameter::U => (domain.min().x, domain.max().x),
                FanParameter::V => (domain.min().y, domain.max().y),
            };
            if let Some(slot) = fans.get_mut(rail) {
                *slot = Some((surface, axis, lo, hi, swept));
            }
            continue;
        }
        let Some(surface) = crate::topology::face::p2::surface(target, rollover.face)? else {
            return Ok(false);
        };
        let surface = surface.clone_for_evaluation()?;
        roll_solver_surface(k, solver.base_mut(), rail, &surface, *rollover, None)?;
    }
    // a rolled side's contact is on the face beyond, past its domain only on an edge's pipe; an
    // unrolled side's as the probe read it. A piece of an edge split at a tangent seam
    // (`inputs.seam_split`) reads a rolled side's contact past the face beyond's box: an end's
    // contact may stand on that face's edge or just past it ([`end_contact_beside`]), where a
    // box ends on the edge
    let mut past_domain = sides.onto;
    for (past, rollover) in past_domain.iter_mut().zip(&rollovers) {
        if let Some(r) = rollover {
            *past = r.onto_edge || inputs.seam_split;
        }
    }
    let past_domain = read_past(solver, inputs, past_domain)?;
    let Some(rolled) = sections(
        k,
        target,
        solver,
        &inputs.offsets,
        past_domain,
        &sides.curve,
        &sides.ts,
        inputs.seam_split,
        sides.look.allows_wrapped_seam_fallback(),
    )?
    else {
        return Ok(false);
    };
    let tolerance = target.tolerance();
    // How far inside the fan the ball must lie (#24374). For a round with one side rolled onto a
    // sharp edge and the other on its own face, that side's contact lies off its face at every
    // section: the ball rolls on the edge at any direction of the fan. The tangency tolerance (10
    // degrees by default) as the margin only refused a ball a few degrees past the face (the L
    // wall's 6.4 degrees, the lobes' 1.0 at r 6.1), which nothing else builds; there it is the
    // kernel's angle tolerance (`SM_ANG_TOL_RAD`, 0.5 degrees), as the solver's angle tests take:
    // along a lone edge, on a flat ledge about a coaxial wall (#22150: a ledge 2.5 wide at r 3,
    // 9.6 degrees past), and along each edge of a chain, whose straight pieces hang past their
    // ledge as its arcs do (#41649: a wall's foot round a corner, the ledge 4 wide at r 4.5, 6.4
    // degrees past). Not where the other side's contact lies off its own face at every section
    // too ([`other_side_wholly_off`]): that side rolls as well, and its roll can take the ball
    // back off the edge. A post's foot round on a ledge whose rim is rounded hangs a hair past the
    // post's top beside the flat (0.6 degrees at r 4.55, the post 4.5 high), but rolled onto the
    // rim's round it touches the post below its top (#43150). There the margin is the tangency
    // tolerance, as before #41649, but on a flat ledge about a coaxial wall: rolled onto that
    // ledge's sharp rim, a post's foot round too large for it is refused naming the size the
    // post's top allows. A ball rolled onto two edges at once keeps the tangency tolerance, as
    // before.
    // Nor where the edge ends at an end of the round's own edge ([`ends_at_own_end`]): there the
    // face between the two runs out to nothing, and the round before it on the chain, whose ball is
    // still on that face, does not roll with it (#43614: the foot of a plate's slope that thins out
    // where the plate's top meets the round top of a bar, 2 degrees short of the plate's top).
    // At the end of the fan where the ball touches the face it rolls off, a round along a lone edge
    // or on such a coaxial ledge has no margin (tangency-labs/solidcraft#41435): its contact lies off
    // that face, so it is on the edge however little it is past it. A margin there refused a ball
    // only just too large for the wall, and the caller then built the round on the wall carried on,
    // up to a ledge beside its edge.
    let one_edge = rollovers.iter().flatten().count() == 1;
    let onto_one_edge = rollovers.iter().flatten().filter(|r| r.onto_edge).count() == 1;
    let past_its_face = match sides.look {
        // the closed form rolls the other side over a smooth edge, as if on one face (#41577)
        LookFor::EdgeOnly | LookFor::EdgeBesideRolled(_) => onto_one_edge,
        LookFor::Any => false,
    };
    let edge_only = sides.look == LookFor::EdgeOnly;
    let ledge =
        one_edge && !edge_only && slight && rolls_off_coaxial_ledge(target, inputs, &rollovers)?;
    let off_its_face = past_its_face || (onto_one_edge && ledge);
    let slight = slight
        && one_edge
        && !edge_only
        && rollovers.iter().flatten().any(|r| r.onto_edge)
        && !ends_at_own_end(target, inputs, &rollovers)?
        && (ledge || !other_side_wholly_off(k, target, inputs, &rollovers, &rolled)?);
    let fan_margin = if past_its_face || slight {
        inputs.tangency.min(ANG_TOL_RAD)
    } else {
        inputs.tangency
    };
    let last = rolled.len().saturating_sub(1);
    // an end's contact may stand just past the face beyond where the round's edge bends (#17221):
    // the section stands across the edge there, and the end face that trims the rail need not (a
    // slot cut through a round post beside its middle)
    let beside_at_ends = inputs.seam_split || edge_is_curved(k, target, inputs.edge)?;
    let mut jumps_sharp_all = [true; 2];
    let mut checked_jump = [false; 2];
    for (index, section) in rolled.iter().enumerate() {
        let t = sides.ts.get(index).copied();
        for (rail, rollover) in rollovers.iter().enumerate() {
            let uv = section.uv_pos(side_of(rail));
            let Some(rollover) = rollover else {
                if check_unrolled == Some(rail) {
                    if let Some(&own_face) = inputs.faces.get(rail) {
                        if off(classify(k, target, own_face, uv, tolerance)?) {
                            return Ok(false);
                        }
                    }
                }
                if onto_one_edge
                    && sides.onto.get(rail) == Some(&true)
                    && jumps_sharp_all.get(rail) == Some(&true)
                {
                    let on_own = inputs
                        .faces
                        .get(rail)
                        .copied()
                        .map(|own_face| classify(k, target, own_face, uv, tolerance))
                        .transpose()?
                        .is_some_and(|cl| !off(cl));
                    if !on_own {
                        if let Some(j) = jumps_sharp_all.get_mut(rail) {
                            *j = false;
                        }
                    } else if let (Some(t), Some(slot)) = (t, solver.base().surface(rail)?) {
                        if let Some(slot_flag) = checked_jump.get_mut(rail) {
                            *slot_flag = true;
                        }
                        let pt = slot.surface.surface.base_point_extending_for_call(k, uv)?;
                        if !contact_crosses_sharp_edge(
                            k,
                            target,
                            &sides.curve,
                            t,
                            pt,
                            sides.candidates.get(rail).map_or(&[][..], Vec::as_slice),
                            tolerance,
                        )? {
                            if let Some(j) = jumps_sharp_all.get_mut(rail) {
                                *j = false;
                            }
                        }
                    }
                }
                continue;
            };
            if rollover.onto_edge {
                // the ball lies in the fan: its direction from the contact is between the
                // fan's end normals, each at least `fan_margin` from it, or none from that of the
                // face it rolls off (`off_its_face`)
                let Some((fan_surface, axis, lo, hi, swept)) =
                    fans.get(rail).and_then(Option::as_ref)
                else {
                    return Ok(false);
                };
                // the fan's end directions: the support's normals at the ends of its fan
                // parameter, at this section's other parameter. Evaluate the underlying pipe
                // clamped to its domain so an infinitesimal solver overshoot past an end
                // (when setup_offset_extension extends along the spine) does not fall onto
                // OffsetSurface's zero-derivative fallback.
                let pipe = match fan_surface.kind() {
                    SurfaceKind::OffsetSurface(o) => o.base_surface(),
                    _ => fan_surface,
                };
                let pipe_dom = pipe.natural_uv_domain_with_nurb(k)?;
                let clamp_coord = |v: f64, lo_v: f64, hi_v: f64| {
                    if lo_v <= hi_v {
                        v.min(hi_v).max(lo_v)
                    } else {
                        v
                    }
                };
                let clamped = Point2::new(
                    clamp_coord(uv.x, pipe_dom.min.x, pipe_dom.max.x),
                    clamp_coord(uv.y, pipe_dom.min.y, pipe_dom.max.y),
                );
                let (mut at_lo, mut at_hi) = (clamped, clamped);
                match axis {
                    FanParameter::U => {
                        at_lo.x = *lo;
                        at_hi.x = *hi;
                    }
                    FanParameter::V => {
                        at_lo.y = *lo;
                        at_hi.y = *hi;
                    }
                }
                let Some(slot) = solver.base().surface(rail)? else {
                    return Ok(false);
                };
                let contact = slot.surface.surface.base_point_extending_for_call(k, uv)?;
                // a swept pipe's fan is the faces' at the edge's middle carried along it, so
                // the ball is held to the faces' own normals at its contact instead; a torus's
                // or a cylinder's fan is the faces' all along
                let (n0, n1) = if *swept {
                    let n0 = match edge::faces(target, rollover.edge, None)?
                        .into_iter()
                        .find(|&f| f != rollover.face)
                    {
                        Some(rolled_off) => outward_normal_near(k, target, rolled_off, contact)?,
                        None => None,
                    };
                    let n1 = outward_normal_near(k, target, rollover.face, contact)?;
                    let (Some(n0), Some(n1)) = (n0, n1) else {
                        return Ok(false);
                    };
                    (n0, n1)
                } else {
                    (
                        pipe.evaluate_normal(k, at_lo, KnotSide::Left, KnotSide::Left)?,
                        pipe.evaluate_normal(k, at_hi, KnotSide::Left, KnotSide::Left)?,
                    )
                };
                let centre =
                    crate::blend::fillet_solver::p2::eval_offset(k, solver.base_mut(), rail, uv)?;
                let off = match inputs.faces.get(rail) {
                    Some(&face) if off_its_face => outward_normal_near(k, target, face, contact)?,
                    _ => None,
                };
                let held = match off {
                    Some(off) => {
                        let (off, beyond) = if off.dot(n0) >= off.dot(n1) {
                            (n0, n1)
                        } else {
                            (n1, n0)
                        };
                        in_fan(centre - contact, off, beyond, [0.0, fan_margin])?
                            && held_by_edge(centre, contact, off, beyond, tolerance)?
                    }
                    None => in_fan(centre - contact, n0, n1, [fan_margin; 2])?,
                };
                if !held {
                    return Ok(false);
                }
                continue;
            }
            if off(classify(k, target, rollover.face, uv, tolerance)?)
                && !(beside_at_ends && (index == 0 || index == last))
                    .then(|| end_contact_beside(k, target, solver, inputs, rail, rollover.face, uv))
                    .transpose()?
                    .unwrap_or(false)
            {
                return Ok(false);
            }
            if onto_one_edge
                && sides.onto.get(rail) == Some(&true)
                && jumps_sharp_all.get(rail) == Some(&true)
            {
                if let (Some(t), Some(slot)) = (t, solver.base().surface(rail)?) {
                    if let Some(slot_flag) = checked_jump.get_mut(rail) {
                        *slot_flag = true;
                    }
                    let pt = slot.surface.surface.base_point_extending_for_call(k, uv)?;
                    if !contact_crosses_sharp_edge(
                        k,
                        target,
                        &sides.curve,
                        t,
                        pt,
                        sides.candidates.get(rail).map_or(&[][..], Vec::as_slice),
                        tolerance,
                    )? {
                        if let Some(j) = jumps_sharp_all.get_mut(rail) {
                            *j = false;
                        }
                    }
                }
            }
        }
    }
    if checked_jump
        .iter()
        .zip(&jumps_sharp_all)
        .any(|(&checked, &jumped)| checked && jumped)
    {
        return Ok(false);
    }
    // the face beyond's offset by the ball, proved not to fold over the whole face
    let Some(first) = rolled.first() else {
        return Ok(false);
    };
    for (rail, rollover) in rollovers.iter().enumerate() {
        let (Some(rollover), Some(&offset)) = (rollover, inputs.offsets.get(rail)) else {
            continue;
        };
        let offset_beyond = if rollover.opposite_normals {
            -offset
        } else {
            offset
        };
        if rollover.onto_edge {
            continue;
        }
        let uv = first.uv_pos(side_of(rail));
        if !offset_proved_regular(k, target, rollover.face, offset_beyond, uv)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Whether a sharp edge `rollovers` rolls onto has a vertex of the round's own edge: the face
/// between the two edges, narrower than the round all along, runs out to nothing there. A ledge
/// beside the round has none (its edge runs on beside the round's). Told by the vertex, not by
/// distance: where an imported body holds that corner as two vertices this is false, and the
/// ball may hang past the face by the smaller margin.
///
/// # Errors
/// Those of the vertex queries.
fn ends_at_own_end(
    target: &Brep,
    inputs: &Inputs,
    rollovers: &[Option<Rollover>; 2],
) -> Result<bool> {
    let own = edge::vertices(target, inputs.edge, None)?;
    for rollover in rollovers.iter().flatten().filter(|r| r.onto_edge) {
        let ends = edge::vertices(target, rollover.edge, None)?;
        if ends.iter().flatten().any(|v| own.contains(&Some(*v))) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether a side `rollovers` leaves on its own face has its contact off that face at every one of
/// `balls`, the sections solved with the other side rolled: that side must roll too, so the ball
/// on the other side's roll alone does not hold.
///
/// # Errors
/// Those of the classifications.
fn other_side_wholly_off(
    k: &Kernel,
    target: &mut Brep,
    inputs: &Inputs,
    rollovers: &[Option<Rollover>; 2],
    balls: &[TsectPnt],
) -> Result<bool> {
    if balls.is_empty() {
        return Ok(false);
    }
    let tolerance = target.tolerance();
    for (rail, (rollover, &face)) in rollovers.iter().zip(&inputs.faces).enumerate() {
        if rollover.is_some() {
            continue;
        }
        let mut wholly = true;
        for ball in balls {
            let uv = ball.uv_pos(side_of(rail));
            if !off(classify(k, target, face, uv, tolerance)?) {
                wholly = false;
                break;
            }
        }
        if wholly {
            return Ok(true);
        }
    }
    Ok(false)
}

/// A side rolled onto an edge, as [`carried_rolled`] tests its balls: the edge's support, the
/// parameter that runs over its fan and that parameter's range, and whether the support is
/// swept about a curve that is neither a line nor a circle ([`EdgeSupport::swept`]).
type RolledFan = (Surface, FanParameter, f64, f64, bool);

/// The most boxes [`nurb_offset_unfolded`] encloses for one face.
const FOLD_BOXES: usize = 131_072;

/// The most times one of [`nurb_offset_unfolded`]'s boxes is halved.
const FOLD_DEPTH: u32 = 32;

/// Whether the offset of `face`'s surface by `offset` (along the surface's normal, as
/// [`crate::blend::fillet_tangent_rollover`]'s fold test takes it) is proved regular and not
/// inside out at every point of the face's parameter box ([`nurb_offset_unfolded`]). Only a
/// surface whose NURB is the surface (a B-spline, a plane, a cone, a sphere, a torus, a surface
/// of revolution or of extrusion; not a net standing in for a definition) is judged. The
/// offset is taken along the NURB's normal `Su x Sv`: the surface's normal is that or its
/// reverse over the whole surface, read at `at`, a point of the face, where the two must agree
/// to within 60 degrees. Anything else is not proved.
///
/// A surface of revolution, a torus among them, is proved on one meridian first
/// ([`offset_proved_on_meridian`]): the boxes over the whole of a thin ring's rational net, as
/// an earlier round leaves on a boss, are proved so slowly that they used up [`FOLD_BOXES`] of
/// them and stayed unproved.
///
/// # Errors
/// Those of the evaluations, the NURB and the bound; a cancellation.
fn offset_proved_regular(
    k: &Kernel,
    target: &Brep,
    face: FaceId,
    offset: f64,
    at: Point2,
) -> Result<bool> {
    use crate::surface::surface::SurfaceKind;
    let Some(surface) = crate::topology::face::p2::surface(target, face)? else {
        return Ok(false);
    };
    let exact = matches!(
        surface.kind(),
        SurfaceKind::BSpline(_)
            | SurfaceKind::Plane(_)
            | SurfaceKind::Cone(_)
            | SurfaceKind::Sphere(_)
            | SurfaceKind::Torus(_)
            | SurfaceKind::SurfOfRevolution(_)
            | SurfaceKind::SurfOfExtrusion(_)
    );
    if !exact || !offset.is_finite() {
        return Ok(false);
    }
    let Some(with) = crate::topology::brep::p3::with_nurb(k, surface)? else {
        return Ok(false);
    };
    let Some(nurb) = with.gw_nurb() else {
        return Ok(false);
    };
    let [_, du, dv, _, _, _] = surface.evaluate_2nd_derivatives(k, at, true, true)?;
    let n = surface.evaluate_normal(
        k,
        at,
        crate::nurbs::knots::Side::Left,
        crate::nurbs::knots::Side::Left,
    )?;
    let cross = du.cross(dv);
    let (facing, length) = (cross.dot(n), cross.length());
    if facing.is_nan() || length.is_nan() || facing.abs() <= 0.5 * length {
        return Ok(false);
    }
    let d = if facing > 0.0 { offset } else { -offset };
    let domain = crate::topology::face::p2::uv_domain(target, face)?;
    let uv_box = [domain.min.x, domain.max.x, domain.min.y, domain.max.y];
    if offset_proved_on_meridian(k, surface, nurb, d, uv_box)? {
        return Ok(true);
    }
    nurb_offset_unfolded_once(k, nurb, d, uv_box)
}

/// How far past the offset asked [`offset_proved_on_meridian`] proves it, as a share of it.
const MERIDIAN_MARGIN: f64 = 1.0 / 1024.0;

/// How far a control point of a net may lie from the surface of revolution the net is read as
/// ([`net_is_revolved`]), as a share of the net's reach from the point on its axis.
const REVOLVED: f64 = 1.0e-11;

/// The least size of the generator [`net_is_revolved`] takes, as a share of the net's reach: on
/// a smaller one a net within [`REVOLVED`] could differ in curvature by more than the margin.
const REVOLVED_GENERATOR: f64 = 1.0e-4;

/// Whether the offset by `d` of `surface`, a surface of revolution (a torus, such as a round on a
/// circular edge leaves), is proved regular and not inside out over `uv_box` of its net `nurb` by
/// one meridian of it. `false` says nothing about the offset.
///
/// Where the net is a surface of revolution ([`net_is_revolved`]), its principal curvatures do
/// not vary along the sweep, so [`unfolded_on`]'s test on a narrow strip of one sweep span, over
/// the whole of the generator's side of `uv_box`, speaks for every meridian. The net is such a
/// surface only to within [`REVOLVED`] of its reach, in its control points, and so in its first
/// and second partials, which are bounded sums of their differences. The strip is therefore
/// proved at `d (1 + m)`, `m` = [`MERIDIAN_MARGIN`]: where both factors `1 - k_i d (1 + m)` are
/// positive, both `1 - k_i d` are at least `m / (1 + m)`, which is far more than a curvature
/// read off a net that near can differ by.
///
/// # Errors
/// Those of reading the net; a cancellation.
fn offset_proved_on_meridian(
    k: &Kernel,
    surface: &Surface,
    nurb: &crate::nurbs::srf_basic::Surface,
    d: f64,
    uv_box: [f64; 4],
) -> Result<bool> {
    let recognised;
    let surface = match surface.kind() {
        SurfaceKind::BSpline(net) => {
            recognised = ignored(net.recognised_analytic(k))?.flatten();
            match &recognised {
                Some(found) => found,
                None => return Ok(false),
            }
        }
        _ => surface,
    };
    let place = match surface.kind() {
        SurfaceKind::SurfOfRevolution(revolved) => revolved.position,
        SurfaceKind::Torus(torus) => torus.base().position,
        _ => return Ok(false),
    };
    let Ok(axis) = place.z_axis().unitize() else {
        return Ok(false);
    };
    let far = d * (1.0 + MERIDIAN_MARGIN);
    for sweep_u in [true, false] {
        if net_is_revolved(nurb, place.origin(), axis, sweep_u)? {
            return meridian_unfolded(k, nurb, far, uv_box, sweep_u);
        }
    }
    Ok(false)
}

/// Whether the net `nurb`, swept along `u` (`sweep_u`) or `v`, is a surface of revolution about
/// the line through `origin` along the unit `axis`, to within [`REVOLVED`] of its reach.
///
/// With `q_ij` a control point's part across the axis, `z_ij` its height along it and `w_ij` its
/// weight (`i` across the sweep, `j` along the generator), that is: `z_ij = z_0j`; `q_ij =
/// (r_j / r_k) q_ik` with `r_j = |q_0j|` and `k` the widest column; `w_ij w_0k = w_0j w_ik`; and
/// column `k` a circle. The surface is then `z(v) axis + r(v) c(u)`, `c` the unit circle. The
/// sweep must be rational quadratic arcs (knots clamped, each inner one double), and an arc with
/// ends `A`, `C`, middle point `B` and weights `w0`, `w1`, `w2` lies on the circle of radius `r`
/// where `A.A = C.C = B.A = B.C = r^2` and `2 w1^2 (B.B - r^2) + w0 w2 (A.C - r^2) = 0`.
///
/// # Errors
/// Those of reading the control points.
fn net_is_revolved(
    nurb: &crate::nurbs::srf_basic::Surface,
    origin: Point3,
    axis: Vec3,
    sweep_u: bool,
) -> Result<bool> {
    let (p, q) = nurb.degrees();
    let (degree, knots, sweep, generator) = if sweep_u {
        (p, nurb.u_knots(), nurb.n(), nurb.m())
    } else {
        (q, nurb.v_knots(), nurb.m(), nurb.n())
    };
    let count = sweep + 1;
    if degree != 2 || count < 3 || count % 2 == 0 || knots.len() != count + 3 {
        return Ok(false);
    }
    let same = |ks: &[f64]| ks.windows(2).all(|w| w.first() == w.last());
    let clamped = knots.get(..3).is_some_and(same) && knots.get(count..).is_some_and(same);
    let doubled = knots.get(3..count).is_some_and(|ks| ks.chunks(2).all(same));
    if !clamped || !doubled {
        return Ok(false);
    }
    // each control point: across the axis, along it, its weight
    let mut net: Vec<Vec<(Vec3, f64, f64)>> = Vec::new();
    let mut reach = 0.0_f64;
    for i in 0..count {
        let mut row = Vec::new();
        for j in 0..=generator {
            let c = if sweep_u {
                nurb.cpt(i, j)?
            } else {
                nurb.cpt(j, i)?
            };
            let from = c.to_euclid() - origin;
            let finite = from.x.is_finite() && from.y.is_finite() && from.z.is_finite();
            if !(finite && c.w != crate::nurbs::math::NOW && c.w > 0.0 && c.w.is_finite()) {
                return Ok(false);
            }
            reach = reach.max(from.length());
            let height = from.dot(axis);
            row.push((from - axis * height, height, c.w));
        }
        net.push(row);
    }
    let Some(first) = net.first() else {
        return Ok(false);
    };
    let mut widest: Option<(usize, f64)> = None;
    for (j, &(across, _, _)) in first.iter().enumerate() {
        let r = across.length();
        if widest.is_none_or(|(_, most)| r > most) {
            widest = Some((j, r));
        }
    }
    let near = REVOLVED * reach;
    let Some((column, radius)) = widest.filter(|&(_, r)| r > near) else {
        return Ok(false);
    };
    // a generator too small beside the reach: its curvatures could differ by too much
    let generator_spans = first.first().is_some_and(|&(across0, height0, _)| {
        first.iter().any(|&(across, height, _)| {
            (across - across0).length() + (height - height0).abs() > REVOLVED_GENERATOR * reach
        })
    });
    if !generator_spans {
        return Ok(false);
    }
    let Some(&(_, _, first_weight)) = first.get(column) else {
        return Ok(false);
    };
    for row in &net {
        let Some(&(widest_across, _, row_weight)) = row.get(column) else {
            return Ok(false);
        };
        for (&(across, height, weight), &(across0, height0, weight0)) in row.iter().zip(first) {
            let off = across * radius - widest_across * across0.length();
            let product = weight0 * row_weight;
            if !((height - height0).abs() <= near
                && off.length() <= near * radius
                && (weight * first_weight - product).abs() <= REVOLVED * product)
            {
                return Ok(false);
            }
        }
    }
    let circle: Vec<(Vec3, f64)> = net
        .iter()
        .filter_map(|row| row.get(column).map(|&(across, _, w)| (across, w)))
        .collect();
    let square = radius * radius;
    let within = near * radius;
    let on = |x: f64| (x - square).abs() <= within;
    for start in (0..sweep).step_by(2) {
        let Some(&[(a, w0), (b, w1), (c, w2)]) = circle.get(start..start + 3) else {
            return Ok(false);
        };
        let middle = 2.0 * w1 * w1 * (b.dot(b) - square) + w0 * w2 * (a.dot(c) - square);
        if !(on(a.dot(a))
            && on(c.dot(c))
            && on(b.dot(a))
            && on(b.dot(c))
            && middle.abs() <= 4.0 * within * w0 * w2)
        {
            return Ok(false);
        }
    }
    Ok(true)
}

/// [`unfolded_on`]'s test of `d` over a strip 2^-19 of the first sweep span wide, at its middle,
/// and the whole generator side of `uv_box` (the sweep along `u` where `sweep_u`), halved along
/// the generator until each box is proved: at most [`FOLD_BOXES`] boxes, each halved at most
/// [`FOLD_DEPTH`] times.
///
/// # Errors
/// A cancellation.
fn meridian_unfolded(
    k: &Kernel,
    nurb: &crate::nurbs::srf_basic::Surface,
    d: f64,
    [u0, u1, v0, v1]: [f64; 4],
    sweep_u: bool,
) -> Result<bool> {
    let (sweep, along, lo, hi) = if sweep_u {
        (nurb.u_knots(), nurb.v_knots(), v0, v1)
    } else {
        (nurb.v_knots(), nurb.u_knots(), u0, u1)
    };
    let finite = sweep.iter().chain(along).all(|x| x.is_finite());
    let within = along.first().is_some_and(|&x| x <= lo)
        && along.last().is_some_and(|&x| hi <= x)
        && lo < hi;
    let Some(&start) = sweep.first() else {
        return Ok(false);
    };
    let Some(&end) = sweep.iter().find(|&&x| x > start) else {
        return Ok(false);
    };
    if !d.is_finite() || !finite || !within {
        return Ok(false);
    }
    let Ok(net) = crate::offset::construction::sheets::witness_net(nurb) else {
        return Ok(false);
    };
    let (middle, half) = (0.5 * (start + end), (end - start) / 1_048_576.0);
    let at = knots_within(along, lo, hi);
    let mut stack: Vec<([f64; 2], u32)> = at
        .iter()
        .zip(at.iter().skip(1))
        .map(|(&a, &b)| ([a, b], 0))
        .collect();
    let mut examined = 0usize;
    while let Some(([a, b], depth)) = stack.pop() {
        k.check_cancelled(OP)?;
        examined += 1;
        if examined > FOLD_BOXES {
            return Ok(false);
        }
        let (s0, s1) = (middle - half, middle + half);
        let cell = if sweep_u {
            [s0, s1, a, b]
        } else {
            [a, b, s0, s1]
        };
        match unfolded_on(&net, d, cell) {
            Unfolded::Proved => {}
            Unfolded::Refused => return Ok(false),
            Unfolded::Open(_) if depth >= FOLD_DEPTH => return Ok(false),
            Unfolded::Open(_) => {
                let m = 0.5 * (a + b);
                stack.push(([a, m], depth + 1));
                stack.push(([m, b], depth + 1));
            }
        }
    }
    Ok(true)
}

/// `lo`, the knots strictly between it and `hi`, each once, and `hi`.
fn knots_within(knots: &[f64], lo: f64, hi: f64) -> Vec<f64> {
    let mut at = vec![lo];
    for &x in knots {
        if x > lo && x < hi && at.last() != Some(&x) {
            at.push(x);
        }
    }
    at.push(hi);
    at
}

/// [`nurb_offset_unfolded`], answered from the kernel's certificates where it was asked of the
/// same net, distance and box before (`Proof::OffsetUnfolded`): its answer is a fact about those
/// numbers, read by no setting of the kernel's, so it is kept as proved.
///
/// # Errors
/// A cancellation, which keeps nothing.
fn nurb_offset_unfolded_once(
    k: &Kernel,
    nurb: &crate::nurbs::srf_basic::Surface,
    d: f64,
    uv_box: [f64; 4],
) -> Result<bool> {
    use crate::geom::certificates::{key_of_content, proved_once, Proof, Rigor};
    let [u0, u1, v0, v1] = uv_box;
    let key = key_of_content(k, Proof::OffsetUnfolded, &[nurb], &[d, u0, u1, v0, v1]);
    let verdict = proved_once(k, key, Rigor::Proved, || {
        Ok(f64::from(u8::from(nurb_offset_unfolded(
            k, nurb, d, uv_box,
        )?)))
    })?;
    Ok(verdict > 0.5)
}

/// Whether the offset of the NURB surface `nurb` by `d` along its normal `Su x Sv` is proved
/// regular and not inside out at every point of the parameter box `uv_box` (`[u0, u1, v0,
/// v1]`, within the knots' range): both factors `1 - k_i d` positive, `k_i` the principal
/// curvatures along that normal. That holds at a point exactly where `I - d II` is positive
/// definite (`II v = k I v` gives `v.(I - d II) v = (1 - k d) v.I v`), and with `X = |Su x
/// Sv|` (`II` is the unnormalised form over `X`) where `A = X I - d II'` is: `A11 > 0` and
/// `det A > 0`. Both are proved on boxes by rounded interval arithmetic
/// ([`crate::blend::fillet_section::interval`]) over the partials' enclosures
/// ([`nurbs_partials_over_box`]), each box within one polynomial piece (the box is first cut
/// at the knot lines inside it), at every point of the box: no point is sampled and no sign is
/// carried across a knot, where a C1 surface's curvature can jump. A box neither proved nor
/// refused is halved across `u` or `v`, whichever halving leaves it nearer to proved; a box
/// where `A11` or `det A` is proved negative refuses. At most [`FOLD_BOXES`] boxes are
/// enclosed, each halved at most [`FOLD_DEPTH`] times, on an explicit stack; past either, or
/// for a non-finite value anywhere in the net, its knots or `d`, nothing is proved.
///
/// Past [`FOLD_ALONE`] halved boxes the open ones are halved a batch at a time on the kernel's
/// workers ([`solidcore_kernel::work_out_beside`]). The answer is the same in any order: which
/// boxes are enclosed follows from each box alone, and it is `true` only where every one of them
/// is proved within both limits.
///
/// # Errors
/// A cancellation.
fn nurb_offset_unfolded(
    k: &Kernel,
    nurb: &crate::nurbs::srf_basic::Surface,
    d: f64,
    uv_box: [f64; 4],
) -> Result<bool> {
    Ok(nurb_offset_unfolded_counted(k, nurb, d, uv_box, FOLD_ALONE)?.is_some())
}

/// [`nurb_offset_unfolded`], its first `alone` halvings one by one: how many boxes it enclosed
/// where every one of them is proved, else `None`.
fn nurb_offset_unfolded_counted(
    k: &Kernel,
    nurb: &crate::nurbs::srf_basic::Surface,
    d: f64,
    uv_box: [f64; 4],
    alone: usize,
) -> Result<Option<usize>> {
    if !d.is_finite() {
        return Ok(None);
    }
    // the enclosures' min and max folds drop a NaN: none may reach them
    let finite_knots = nurb
        .u_knots()
        .iter()
        .chain(nurb.v_knots())
        .all(|x| x.is_finite());
    let finite_net = nurb
        .cpts()
        .iter()
        .flatten()
        .all(|c| c.x.is_finite() && c.y.is_finite() && c.z.is_finite() && c.w.is_finite());
    if !finite_knots || !finite_net {
        return Ok(None);
    }
    let [u0, u1, v0, v1] = uv_box;
    let (Some(&ku0), Some(&ku1), Some(&kv0), Some(&kv1)) = (
        nurb.u_knots().first(),
        nurb.u_knots().last(),
        nurb.v_knots().first(),
        nurb.v_knots().last(),
    ) else {
        return Ok(None);
    };
    let within = ku0 <= u0 && u0 < u1 && u1 <= ku1 && kv0 <= v0 && v0 < v1 && v1 <= kv1;
    if !within {
        return Ok(None);
    }
    let Ok(net) = crate::offset::construction::sheets::witness_net(nurb) else {
        return Ok(None);
    };
    // the box cut at the knot lines inside it: each cell on one polynomial piece
    let us = knots_within(nurb.u_knots(), u0, u1);
    let vs = knots_within(nurb.v_knots(), v0, v1);
    let mut examined = 0usize;
    let mut stack: Vec<OpenBox> = Vec::new();
    for (&a, &b) in us.iter().zip(us.iter().skip(1)) {
        for (&c, &e) in vs.iter().zip(vs.iter().skip(1)) {
            k.check_cancelled(OP)?;
            examined += 1;
            if examined > FOLD_BOXES {
                return Ok(None);
            }
            let cell = [a, b, c, e];
            match unfolded_on(&net, d, cell) {
                Unfolded::Proved => {}
                Unfolded::Refused => return Ok(None),
                Unfolded::Open(open) => stack.push((cell, 0, open)),
            }
        }
    }
    let mut halved = 0usize;
    while !stack.is_empty() {
        k.check_cancelled(OP)?;
        let batch = if halved < alone || solidcore_kernel::works_alone(k) {
            1
        } else {
            FOLD_BATCH
        };
        let mut shares: Vec<Vec<OpenBox>> = Vec::new();
        let mut taken = 0usize;
        while taken < batch {
            let most = FOLD_SHARE.min(batch - taken);
            let share: Vec<OpenBox> = std::iter::from_fn(|| stack.pop()).take(most).collect();
            if share.is_empty() {
                break;
            }
            taken += share.len();
            shares.push(share);
        }
        halved += taken;
        examined += 4 * taken;
        let too_deep = |&(_, depth, _): &OpenBox| depth >= FOLD_DEPTH;
        if examined > FOLD_BOXES || shares.iter().flatten().any(too_deep) {
            return Ok(None);
        }
        let halve_all = |share: &[OpenBox]| -> Option<Vec<OpenBox>> {
            let mut left = Vec::new();
            for &item in share {
                left.extend(halve_open(&net, d, item)?);
            }
            Some(left)
        };
        let beside = if shares.len() > 1 {
            solidcore_kernel::work_out_beside(k, shares.len(), |wk, i| {
                wk.check_cancelled(OP)?;
                Ok(shares.get(i).and_then(|share| halve_all(share)))
            })
        } else {
            None
        };
        let answers: Vec<Result<Option<Vec<OpenBox>>>> = match beside {
            Some(made) => made.into_iter().map(|answer| answer.take(k)).collect(),
            None => shares.iter().map(|share| Ok(halve_all(share))).collect(),
        };
        for answer in answers {
            match answer? {
                Some(left) => stack.extend(left),
                None => return Ok(None),
            }
        }
    }
    Ok(Some(examined))
}

/// How many boxes [`nurb_offset_unfolded`] halves one by one before it hands batches of them to
/// the kernel's workers: most faces are proved, or refused, within a few.
const FOLD_ALONE: usize = 128;

/// The most open boxes of one batch.
const FOLD_BATCH: usize = 256;

/// The boxes of a batch one worker takes at a time (some tenths of a millisecond).
const FOLD_SHARE: usize = 16;

/// A box [`nurb_offset_unfolded`] has yet to prove: its sides, how often it was halved, and what
/// chooses how to halve it.
type OpenBox = ([f64; 4], u32, Open);

/// The halves of the open box `(cell, depth, open)` still open: it is halved across `u` or across
/// `v`, whichever leaves its halves the nearer to proved (the larger of the two halvings' least
/// lower bound; on a tie, across its larger extent). `None` where a half is refused, either way.
fn halve_open(
    net: &crate::blend::fillet_section::station::Nurbs,
    d: f64,
    (cell, depth, open): OpenBox,
) -> Option<Vec<OpenBox>> {
    let [a, b, c, e] = cell;
    let (mu, mv) = (0.5 * (a + b), 0.5 * (c + e));
    let mut best: Option<((f64, f64), Halving)> = None;
    let across = [
        ([[a, mu, c, e], [mu, b, c, e]], open.u_extent),
        ([[a, b, c, mv], [a, b, mv, e]], open.v_extent),
    ];
    for (halves, extent) in across {
        let judged = halves.map(|half| (half, unfolded_on(net, d, half)));
        let mut least = f64::INFINITY;
        for (_, verdict) in &judged {
            match verdict {
                Unfolded::Proved => {}
                Unfolded::Refused => return None,
                Unfolded::Open(o) => least = least.min(o.score),
            }
        }
        let better = best.as_ref().is_none_or(|((score, longest), _)| {
            least > *score || (least == *score && extent > *longest)
        });
        if better {
            best = Some(((least, extent), judged));
        }
    }
    let mut left = Vec::new();
    for (half, verdict) in best.map(|(_, judged)| judged).into_iter().flatten() {
        if let Unfolded::Open(o) = verdict {
            left.push((half, depth + 1, o));
        }
    }
    Some(left)
}

/// A box halved, each half with [`unfolded_on`]'s answer.
type Halving = [([f64; 4], Unfolded); 2];

/// [`unfolded_on`]'s answer for one box.
enum Unfolded {
    /// Regular and not inside out at every point of the box.
    Proved,
    /// Proved to fold or turn inside out somewhere in the box, or not enclosed.
    Refused,
    /// Neither, with what chooses how to halve the box.
    Open(Open),
}

/// An open box of [`nurb_offset_unfolded`]: what chooses how to halve it.
#[derive(Debug, Clone, Copy)]
struct Open {
    /// The lesser of the two lower bounds (`A11`, `det A`; minus infinity where the normal is
    /// not proved non-zero).
    score: f64,
    /// Its extent across `u`: its side times the largest magnitude of `Su` over it.
    u_extent: f64,
    /// Its extent across `v`.
    v_extent: f64,
}

/// [`nurb_offset_unfolded`]'s test on the box `[ua, ub] x [va, vb]` of the net `net`.
fn unfolded_on(
    net: &crate::blend::fillet_section::station::Nurbs,
    d: f64,
    [ua, ub, va, vb]: [f64; 4],
) -> Unfolded {
    use crate::blend::fillet_section::interval::Ivl;
    use crate::blend::fillet_section::series::V3;
    let dot = |a: V3<Ivl>, b: V3<Ivl>| a.x * b.x + a.y * b.y + a.z * b.z;
    let Ok(p) = crate::blend::fillet_section::certificate::nurbs_partials_over_box(
        net, ua, ub, va, vb, 2, 0,
    ) else {
        return Unfolded::Refused;
    };
    let (su, sv) = (p.at(1, 0), p.at(0, 1));
    let size = |a: V3<Ivl>| a.x.mag().max(a.y.mag()).max(a.z.mag());
    let open = |score: f64| {
        Unfolded::Open(Open {
            score,
            u_extent: (ub - ua) * size(su),
            v_extent: (vb - va) * size(sv),
        })
    };
    let normal = V3 {
        x: su.y * sv.z - su.z * sv.y,
        y: su.z * sv.x - su.x * sv.z,
        z: su.x * sv.y - su.y * sv.x,
    };
    let x2 = dot(normal, normal);
    if !x2.is_positive() {
        return open(f64::NEG_INFINITY);
    }
    let x = x2.sqrt();
    let di = Ivl::from(d);
    let a11 = x * dot(su, su) - di * dot(p.at(2, 0), normal);
    let a12 = x * dot(su, sv) - di * dot(p.at(1, 1), normal);
    let a22 = x * dot(sv, sv) - di * dot(p.at(0, 2), normal);
    let det = a11 * a22 - a12 * a12;
    if a11.hi < 0.0 || det.hi < 0.0 {
        return Unfolded::Refused;
    }
    if a11.is_positive() && det.is_positive() {
        Unfolded::Proved
    } else if a11.lo.is_nan() || det.lo.is_nan() {
        open(f64::NEG_INFINITY)
    } else {
        open(a11.lo.min(det.lo))
    }
}

/// The most pieces one rolled rail is cut into for one face's bound ([`rail_clear_of`]).
const RAIL_PIECES: usize = 512;

/// The most times one rolled rail's piece is halved ([`rail_clear_of`]).
const RAIL_DEPTH: u32 = 24;

impl SessionObjects<'_> {
    /// Whether every rail of solver `id` rolled over a smooth far edge of its face before the
    /// trace ([`rails_wholly_past`]) lies on the face beyond, proved on the rail as traced and
    /// trimmed ([`rail_within_face`]): the acceptance of that rollover, which the sections
    /// [`rails_wholly_past`] solves only propose. `false` where a rail is not proved so, also
    /// where its proof fails ([`ignored`]). A rollover decided in closed form
    /// ([`tangent_rollover_supports`], [`RolloverProof::ClosedForm`]) is not taken again here.
    ///
    /// # Errors
    /// [`SolidError::Unported`] and a cancellation from the proofs; those of the lookups.
    pub(super) fn rolled_rails_on_their_faces(
        &mut self,
        k: &Kernel,
        id: FilletSolverId,
    ) -> Result<bool> {
        let (rolled, rolled_edges, proof, geoms, fit, edgeuses, crossed, seam_split) = {
            let base = self.solver(id)?.base();
            (
                base.rolled_faces,
                base.rolled_edges,
                base.rollover_proof,
                base.fillet_geoms(),
                base.approx_tol_3d,
                base.edgeuses,
                base.crossed_seams,
                base.seam_split,
            )
        };
        if proof == RolloverProof::ClosedForm || rolled.iter().all(Option::is_none) {
            return Ok(true);
        }
        for g in geoms {
            for (which, onto) in rolled.iter().enumerate() {
                let Some(onto) = *onto else {
                    continue;
                };
                let Some(rail) = self.pseudo.geom(g)?.rail(which) else {
                    return Ok(false);
                };
                let orig_face = match edgeuses.get(which).copied().flatten() {
                    Some(eu) => eu1::face(self.target, eu)?,
                    None => None,
                };
                let within = match rolled_edges.get(which).copied().flatten() {
                    Some(rolled) => {
                        rail_on_edge(k, &*self.target, &self.pseudo, rail, rolled.edge, fit)
                    }
                    None => rail_within_face(
                        k,
                        self.target,
                        &self.pseudo,
                        rail,
                        onto,
                        orig_face,
                        crossed.and_then(|seams| seams.get(which).copied()),
                        fit,
                        seam_split,
                    ),
                };
                if ignored(within)? != Some(true) {
                    return Ok(false);
                }
                if let Some(rolled) = rolled_edges.get(which).copied().flatten() {
                    if !self.point_ride_held(k, id, g, which, rolled.edge, onto)? {
                        return Ok(false);
                    }
                }
            }
        }
        Ok(true)
    }

    /// Whether geometry `g` of solver `id`, its rail `which` rolled onto `side` between the face it
    /// rolled off and `beyond`, is no piece that rides an edge up to a point
    /// ([`crate::blend::ride_to_point::PointRide`]), or is one whose balls the edge holds as traced
    /// ([`balls_held_by_edge`]): that roll is asked for, not proposed from the ball's sections.
    ///
    /// # Errors
    /// Those of the lookups, the evaluations and the drops; a cancellation.
    fn point_ride_held(
        &self,
        k: &Kernel,
        id: FilletSolverId,
        g: crate::blend::fillet_geom::p1::FilletGeomId,
        which: usize,
        side: EdgeId,
        beyond: FaceId,
    ) -> Result<bool> {
        let base = self.solver(id)?.base();
        let Some(ride) = base.point_ride else {
            return Ok(true);
        };
        let other = usize::from(which == 0);
        let (Some(rail), Some(eu), Some(slot)) = (
            self.pseudo.geom(g)?.rail(other),
            base.edgeuse(other)?,
            base.surface(other)?,
        ) else {
            return Ok(false);
        };
        let (Some((curve, lo, hi)), Some(face)) =
            (rail_span(&self.pseudo, rail)?, eu1::face(self.target, eu)?)
        else {
            return Ok(false);
        };
        balls_held_by_edge(
            k,
            self.target,
            (&curve, Extent1d::from_min_max(lo, hi)),
            face,
            slot.surface.offset_distance().abs(),
            base.approx_tol_3d,
            side,
            [ride.face, beyond],
        )
    }
}

/// The curve of rail `rail` of the fillet B-rep `pseudo` and its trimmed span `[lo, hi]`, or `None`
/// where the span is empty or not finite.
///
/// # Errors
/// Those of the curve and interval lookups.
fn rail_span(pseudo: &FilletBrep, rail: EdgeId) -> Result<Option<(Curve, f64, f64)>> {
    let fillets = pseudo.brep();
    let Some(curve) = edge::curve(fillets, rail)?.cloned() else {
        return Ok(None);
    };
    // `trim_rail_and_uv_curves` trims `curve` in place without rewriting `edge::interval`:
    // intersect the edge interval with the curve's natural interval so we always inspect the
    // trimmed rail span.
    let nat = curve.natural_interval();
    let edge_ivl = edge::interval(fillets, rail)?;
    let (lo, hi) = if edge_ivl.min().is_finite()
        && edge_ivl.max().is_finite()
        && edge_ivl.min() < edge_ivl.max()
    {
        let ilo = edge_ivl.min().max(nat.min());
        let ihi = edge_ivl.max().min(nat.max());
        if ilo < ihi {
            (ilo, ihi)
        } else {
            (nat.min(), nat.max())
        }
    } else {
        (nat.min(), nat.max())
    };
    if !lo.is_finite() || !hi.is_finite() || lo >= hi {
        return Ok(None);
    }
    Ok(Some((curve, lo, hi)))
}

/// Whether rail `rail` of the fillet B-rep `pseudo` lies on the sharp edge `edge_id` it rolled
/// onto: its middle and its trimmed ends drop onto that edge's curve within its interval and
/// within the bound [`rail_within_face`] uses for a face (`fit` and the edge's zone). The fan is
/// proved at the carry's sections, not here.
///
/// # Errors
/// Those of the lookups, the drop and the evaluations.
fn rail_on_edge(
    k: &Kernel,
    target: &Brep,
    pseudo: &FilletBrep,
    rail: EdgeId,
    edge_id: EdgeId,
    fit: f64,
) -> Result<bool> {
    let Some((curve, lo, hi)) = rail_span(pseudo, rail)? else {
        return Ok(false);
    };
    let Some(edge_curve) = edge::curve(target, edge_id)?.cloned() else {
        return Ok(false);
    };
    let edge_ivl = edge::interval(target, edge_id)?;
    let tolerance = target.tolerance();
    let zone = tolerance.max(edge::tolerance(target, edge_id)?);
    if !fit.is_finite() || !zone.is_finite() {
        return Ok(false);
    }
    let surface_tol = fit.max(tolerance);
    // rounded up: the sum and the product, gamma_2
    let gap = (surface_tol + 2.0 * zone) * (1.0 + crate::nurbs::math::gamma(2));
    for t in [0.5 * (lo + hi), lo, hi] {
        let p = curve.evaluate_point(k, t)?;
        let on = edge_curve.drop_point(
            k,
            &edge_ivl,
            p,
            None,
            crate::math::BIG_DOUBLE,
            None,
            SolverOperation::Minimize,
        )?;
        if !on.success || on.parameter < edge_ivl.min() || on.parameter > edge_ivl.max() {
            return Ok(false);
        }
        let q = edge_curve.evaluate_point(k, on.parameter)?;
        if (p - q).length() > gap {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Whether the rail edge `rail` of the fillet B-rep `pseudo` lies on face `face` of `target`:
/// a point of it (its middle, dropped on the face's surface) classifies on the face, its trimmed
/// ends lie on the face (or its boundary), and the rail is farther than `fit + 2 zone` from every
/// other face across an edge of the face ([`rail_clear_of`]). Where a trimmed end terminates on an
/// adjacent face `other` (other than `orig_face`, the narrow face the rail rolled off of), the
/// rail must leave `other` strictly into `face`'s interior within a small end inset and stay
/// farther than `fit + 2 zone` from `other` over the entire interior between insets
/// ([`rail_clear_with_end_touches`]).
///
/// `fit` is the solver's fit tolerance, how far the traced rail may lie from the face's surface;
/// `zone` the largest tolerance of the face's edges, how far an edge's curve may lie from either
/// face it bounds; each is at least `target`'s tolerance. A rail without a curve or whose curve
/// has no B-spline form this proof reads, a face without a surface or with an edge that has no
/// face across and is no seam, a point farther than the fit from the face's surface, or a rail
/// that leaves the face in its interior is not proved.
///
/// # Errors
/// Those of the lookups, the evaluations, the drop, the classification and the bounds.
#[allow(clippy::too_many_arguments)]
fn rail_within_face(
    k: &Kernel,
    target: &mut Brep,
    pseudo: &FilletBrep,
    rail: EdgeId,
    face: FaceId,
    orig_face: Option<FaceId>,
    transferred: Option<EdgeId>,
    fit: f64,
    seam_split: bool,
) -> Result<bool> {
    let Some((curve, lo, hi)) = rail_span(pseudo, rail)? else {
        return Ok(false);
    };
    let tolerance = target.tolerance();
    if !fit.is_finite() {
        return Ok(false);
    }
    let surface_tol = fit.max(tolerance);
    let Some(surface) = crate::topology::face::p2::surface(target, face)? else {
        return Ok(false);
    };
    let surface = surface.clone_for_evaluation()?;
    let face_domain = crate::topology::face::p2::uv_domain(target, face)?;
    let domain = surface.natural_uv_domain_with_nurb(k)?;
    let middle = curve.evaluate_point(k, 0.5 * (lo + hi))?;
    let middle_interior = point_on_face(
        k,
        target,
        face,
        &surface,
        &face_domain,
        &domain,
        middle,
        surface_tol,
        tolerance,
        true,
    )?;
    if !middle_interior
        && !point_on_face(
            k,
            target,
            face,
            &surface,
            &face_domain,
            &domain,
            middle,
            surface_tol,
            tolerance,
            false,
        )?
    {
        return Ok(false);
    }
    let Some(pieces) = rail_pieces_with_kernel(Some(k), &curve, lo, hi)? else {
        return Ok(false);
    };
    let mut others: Vec<FaceId> = Vec::new();
    let mut zone = tolerance;
    let mut on_coplanar_split = false;
    let face_plane = match support_of(target, face)? {
        Some(plane @ Support::Plane(..)) => Some(plane),
        _ => None,
    };
    for e in face_p4::edges(target, face, None, false, None)? {
        let edge_zone = edge::tolerance(target, e)?;
        if !edge_zone.is_finite() {
            return Ok(false);
        }
        zone = zone.max(edge_zone);
        // an edge with no face across (a sheet's or a laminar edge) leaves nothing to measure
        // the crossing against; a seam (the face on both sides) bounds nothing
        let (mut across, mut uses_here) = (false, 0usize);
        for eu in edge::edgeuses(target, e, None, None)? {
            match eu1::face(target, eu)? {
                Some(f) if f == face => uses_here += 1,
                Some(f) => {
                    across = true;
                    if !others.contains(&f) {
                        others.push(f);
                    }
                    if !middle_interior && !on_coplanar_split {
                        if let Some(a) = face_plane {
                            if matches!(
                                support_of(target, f)?,
                                Some(b @ Support::Plane(..))
                                    if same_analytic_support(a, b, tolerance)
                            ) && rail_on_edge(k, target, pseudo, rail, e, fit)?
                            {
                                on_coplanar_split = true;
                            }
                        }
                    }
                }
                None => {}
            }
        }
        if !across && uses_here < 2 {
            return Ok(false);
        }
    }
    if !middle_interior && !on_coplanar_split {
        return Ok(false);
    }
    // rounded up: the sum and the product, gamma_2
    let gap = (surface_tol + 2.0 * zone) * (1.0 + crate::nurbs::math::gamma(2));
    let ctx = RailEndCheck {
        rail,
        face,
        orig_face,
        transferred,
        surface: &surface,
        face_domain: &face_domain,
        domain: &domain,
        curve: &curve,
        lo,
        hi,
        surface_tol,
        tolerance,
        gap,
        seam_split,
        on_coplanar_split,
    };
    for other in others {
        let bound_box = trimmed_box(k, target, other)?;
        if rail_clear_of_within(k, target, other, bound_box.as_ref(), &pieces, gap)? {
            continue;
        }
        if rail_clear_of_shared_edges(
            k,
            target,
            pseudo,
            rail,
            face,
            other,
            &curve,
            &pieces,
            fit,
            gap,
            middle_interior,
        )? {
            continue;
        }
        if !rail_clear_with_end_touches(k, target, pseudo, &ctx, other)? {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Parameters shared by [`rail_clear_with_end_touches`] and [`end_inset_clear_of`].
struct RailEndCheck<'a> {
    rail: EdgeId,
    face: FaceId,
    orig_face: Option<FaceId>,
    transferred: Option<EdgeId>,
    surface: &'a Surface,
    face_domain: &'a Extent2d,
    domain: &'a Extent2d,
    curve: &'a Curve,
    lo: f64,
    hi: f64,
    surface_tol: f64,
    tolerance: f64,
    gap: f64,
    /// The rail is a piece's of an edge split at a tangent seam (`FilletSolver::seam_split`):
    /// its end may touch a face across that seam ([`seam_section_end`]).
    seam_split: bool,
    /// The rail runs along a coplanar split edge bounding `face`, so its points classify on
    /// `face`'s boundary rather than strictly in its interior.
    on_coplanar_split: bool,
}

/// Whether `point` drops onto `surface` within `surface_tol` and classifies on `face` (strictly
/// interior when `interior_only`, else interior or boundary). Tries `face_domain` first so points
/// on a periodic seam land in the face's own period, falling back to `natural_domain`.
///
/// # Errors
/// Those of the drop, evaluation and classification.
#[allow(clippy::too_many_arguments)]
fn point_on_face(
    k: &Kernel,
    target: &mut Brep,
    face: FaceId,
    surface: &Surface,
    face_domain: &Extent2d,
    natural_domain: &Extent2d,
    point: Point3,
    surface_tol: f64,
    tolerance: f64,
    interior_only: bool,
) -> Result<bool> {
    for search in [face_domain, natural_domain] {
        let dropped =
            surface.drop_point::<NoObject>(k, point, search, &DropPointOptions::default())?;
        if !dropped.success {
            continue;
        }
        let foot = surface.evaluate_point(k, dropped.result_uv)?;
        let off_surface = (foot - point).length();
        if off_surface.is_nan() || off_surface > surface_tol {
            continue;
        }
        let class = classify(k, target, face, dropped.result_uv, tolerance)?;
        let on = if interior_only {
            class == PointClassType::Face
        } else {
            !off(class)
        };
        if on {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether the fillet vertex `vertex` in `pseudo` is an end of a Join's shared section.
///
/// # Errors
/// Those of the vertex lookup.
fn is_shared_section(pseudo: &FilletBrep, vertex: VertexId) -> Result<bool> {
    Ok(matches!(
        pseudo.fillet_vertex(vertex)?.fillet_vertex_type(),
        FilletVertexType::JoinSection | FilletVertexType::Mate
    ))
}

/// Whether the fillet vertex `vertex` in `pseudo` is an end of a Join's shared section
/// classified on face `face` or on one that shares an edge with it: the section where an
/// edge split at a tangent seam its ball's contact crosses ([`crate::blend::contact_crossings`])
/// passes from one round to the next. The section's end is on the seam between the two rounds'
/// faces and is classified on the first round's (`fillet_corner::topology::join`), so on
/// `face` itself where the round before this one rolls on it.
///
/// # Errors
/// Those of the topology lookups.
fn seam_section_end(
    target: &Brep,
    pseudo: &FilletBrep,
    vertex: VertexId,
    face: FaceId,
) -> Result<bool> {
    if !is_shared_section(pseudo, vertex)?
        || !matches!(
            pseudo.fillet_vertex(vertex)?.point_class_object(),
            Some(EntityRef::Face(_))
        )
    {
        return Ok(false);
    }
    rail_end_touches_face(target, pseudo, vertex, face, true)
}

/// Whether the fillet vertex `vertex` in `pseudo` classifies on a target entity incident to
/// `face` (an edge or edgeuse bounding `face`, a vertex of `face`, or `face` itself), or, with
/// `beside` (a piece of an edge split at a tangent seam), on a face that shares an edge with
/// `face`: a Join's section at a vertex where an edge was split
/// because its ball's contact crosses a tangent seam ([`crate::blend::contact_crossings`]) ends
/// on that seam, and is classified on the face on one side of it
/// (`fillet_corner::topology::join`). The caller holds the end within the gap of `face` too.
///
/// # Errors
/// Those of the topology lookups.
fn rail_end_touches_face(
    target: &Brep,
    pseudo: &FilletBrep,
    vertex: VertexId,
    face: FaceId,
    beside: bool,
) -> Result<bool> {
    let Some(entity) = pseudo.fillet_vertex(vertex)?.point_class_object() else {
        return Ok(false);
    };
    match entity {
        EntityRef::Face(f) => {
            if f == face {
                return Ok(true);
            }
            if !beside {
                return Ok(false);
            }
            for e in face_p4::edges(target, f, None, false, None)? {
                if edge::faces(target, e, None)?.contains(&face) {
                    return Ok(true);
                }
            }
            Ok(false)
        }
        EntityRef::Edge(e) => Ok(edge::faces(target, e, None)?.contains(&face)),
        EntityRef::Edgeuse(eu) => match eu1::edge(target, eu)? {
            Some(e) => Ok(edge::faces(target, e, None)?.contains(&face)),
            None => Ok(false),
        },
        EntityRef::Vertex(v) => Ok(crate::topology::vertex::faces(target, v)?.contains(&face)),
        _ => Ok(false),
    }
}

/// Finds a small parameter inset from `ctx.lo` (`at_start`) or `ctx.hi` where `ctx.curve` has
/// moved strictly clear of `other` (certified lower bound `> 1.5 * ctx.gap`) while staying
/// strictly inside `ctx.face` along the departure stub. Returns `None` if no inset up to 5% of
/// the rail's parameter span clears `other` cleanly inside `ctx.face`; in a seam split session
/// (`ctx.seam_split`), up to nine tenths of it. A piece of an edge split where its ball's
/// contact crosses a tangent seam ([`crate::blend::contact_crossings`]) may be short, its rail
/// running from near the seam to the seam itself: a twentieth of its span does not leave the
/// seam's gap, while the rail lies on `ctx.face` there (each stub point is checked on it), so it
/// cannot cross into `other`, whose boundary with `ctx.face` the seam is. The stub is then checked
/// at sixteen points, not three.
///
/// # Errors
/// Those of the evaluations, distance bounds, drops and classifications.
fn end_inset_clear_of(
    k: &Kernel,
    target: &mut Brep,
    ctx: &RailEndCheck<'_>,
    other: FaceId,
    at_start: bool,
) -> Result<Option<f64>> {
    const FRACTIONS: [f64; 7] = [1e-5, 1e-4, 1e-3, 5e-3, 1e-2, 2.5e-2, 5e-2];
    const SEAM_FRACTIONS: [f64; 5] = [0.1, 0.25, 0.5, 0.75, END_STUB];
    const STUB_STEPS: [f64; 3] = [0.25, 0.5, 0.75];
    const SEAM_STUB_STEPS: u32 = 16;
    let span = ctx.hi - ctx.lo;
    if !span.is_finite() || span <= 0.0 {
        return Ok(None);
    }
    let clear_want = END_CLEARANCE * ctx.gap;
    let bound_want = 2.0 * ctx.gap;
    let seam: &[f64] = if ctx.seam_split { &SEAM_FRACTIONS } else { &[] };
    for &frac in FRACTIONS.iter().chain(seam) {
        let delta = frac * span;
        let t_in = if at_start {
            ctx.lo + delta
        } else {
            ctx.hi - delta
        };
        let q = ctx.curve.evaluate_point(k, t_in)?;
        // The old plane continues under a transferred rail. Measure
        // clearance from its trimmed boundary, as for the interior.
        if let Some(seam) = ctx.transferred.filter(|_| ctx.orig_face == Some(other)) {
            if !clear_of_seam(k, target, seam, &[point_piece(q)], clear_want)? {
                continue;
            }
        } else {
            let lower = crate::query::distance_bound::face_distance_lower_bound(
                k, target, other, q, bound_want,
            )?;
            if (lower.is_nan() || lower <= clear_want)
                && !clear_of_shared_edges(
                    k,
                    target,
                    ctx.face,
                    other,
                    &[point_piece(q)],
                    clear_want,
                )?
            {
                continue;
            }
        }
        if !point_on_face(
            k,
            target,
            ctx.face,
            ctx.surface,
            ctx.face_domain,
            ctx.domain,
            q,
            ctx.surface_tol,
            ctx.tolerance,
            !ctx.on_coplanar_split,
        )? {
            continue;
        }
        if let Some(seam) = ctx.transferred.filter(|_| ctx.orig_face == Some(other)) {
            let Some(curve) = edge::curve(target, seam)? else {
                return Ok(None);
            };
            let Some((a, b)) =
                super::straight_seam(k, curve, &edge::interval(target, seam)?, CURVE_TOL)?
            else {
                return Ok(None);
            };
            let Some(normal) =
                crate::blend::carried_face::plane_normal(k, target, other, ctx.tolerance)?
            else {
                return Ok(None);
            };
            let Ok(mut inward) = normal.cross(b - a).unitize() else {
                return Ok(None);
            };
            // Orient the seam's transverse direction by the classified interior point.
            let side = (q - a).dot(inward);
            if !side.is_finite() || side.abs() <= ctx.gap {
                continue;
            }
            if side < 0.0 {
                inward = -inward;
            }
            let (lo, hi) = if at_start {
                (ctx.lo, t_in)
            } else {
                (t_in, ctx.hi)
            };
            let Some(stub) = rail_pieces_with_kernel(Some(k), ctx.curve, lo, hi)? else {
                return Ok(None);
            };
            if !stub_on_inward_side(&stub, [a, b], inward, ctx.gap) {
                return Ok(None);
            }
        }
        let steps: Vec<f64> = if frac > 5e-2 {
            (1..SEAM_STUB_STEPS)
                .map(|i| f64::from(i) / f64::from(SEAM_STUB_STEPS))
                .collect()
        } else {
            STUB_STEPS.to_vec()
        };
        for step in steps {
            let t = if at_start {
                ctx.lo + step * delta
            } else {
                ctx.hi - step * delta
            };
            let pt = ctx.curve.evaluate_point(k, t)?;
            if !point_on_face(
                k,
                target,
                ctx.face,
                ctx.surface,
                ctx.face_domain,
                ctx.domain,
                pt,
                ctx.surface_tol,
                ctx.gap,
                false,
            )? {
                return Ok(None);
            }
        }
        return Ok(Some(t_in));
    }
    Ok(None)
}

/// A transferred rail can double back across the seam between the face
/// samples. Bound its whole departure in the tangent plane. With positive
/// weights the signed distance is bounded by the projected control points.
/// Compare against both ends of the chord to cover rounding in its normal,
/// reserving the seam's own deviation out of the existing boundary zone.
fn stub_on_inward_side(stub: &[RailPiece], ends: [Point3; 2], inward: Vec3, gap: f64) -> bool {
    use crate::blend::fillet_section::interval::Ivl;
    let margin = Ivl::from(gap) - Ivl::from(CURVE_TOL);
    !stub.is_empty()
        && stub.iter().all(|piece| {
            let error = Ivl::new(-piece.err, piece.err);
            !piece.h.is_empty()
                && piece.h.iter().all(|&[x, y, z, w]| {
                    let w = Ivl::from(w) + error;
                    w.is_positive()
                        && ends.iter().all(|p| {
                            let offset = |v, origin| Ivl::from(v) + error - Ivl::from(origin) * w;
                            let distance = offset(x, p.x) * Ivl::from(inward.x)
                                + offset(y, p.y) * Ivl::from(inward.y)
                                + offset(z, p.z) * Ivl::from(inward.z);
                            (distance + margin * w).is_positive()
                        })
                })
        })
}

/// Certifies that `ctx.rail` stays clear of `other` everywhere except at trimmed end(s) that
/// explicitly terminate on `other` (an End face, Join seam neighbour, or Turn side face).
/// A rail can touch the face it rolled off at a shared section of a split edge
/// ([`seam_section_end`]) or at the seam of a transferred contact. For the latter
/// the trimmed seam bounds the departure and the interior of the rail. A rail with neither end on
/// `other` has to be clear of it over its whole length.
///
/// # Errors
/// Those of the topology lookups, evaluations, distance bounds and curve decomposition.
fn rail_clear_with_end_touches(
    k: &Kernel,
    target: &mut Brep,
    pseudo: &FilletBrep,
    ctx: &RailEndCheck<'_>,
    other: FaceId,
) -> Result<bool> {
    let own = ctx.orig_face == Some(other);
    if own && !ctx.seam_split && ctx.transferred.is_none() {
        return Ok(false);
    }
    let p_lo = ctx.curve.evaluate_point(k, ctx.lo)?;
    let p_hi = ctx.curve.evaluate_point(k, ctx.hi)?;
    for pt in [p_lo, p_hi] {
        if !point_on_face(
            k,
            target,
            ctx.face,
            ctx.surface,
            ctx.face_domain,
            ctx.domain,
            pt,
            ctx.surface_tol,
            ctx.gap,
            false,
        )? {
            return Ok(false);
        }
    }
    let fillets = pseudo.brep();
    let v_start = edge::start_vertex(fillets, ctx.rail)?;
    let v_end = edge::end_vertex(fillets, ctx.rail)?;
    let (v_lo, v_hi) = match (v_start, v_end) {
        (Some(vs), Some(ve)) => {
            let ps = crate::topology::vertex::point(fillets, vs)?;
            if ps.distance(p_lo) <= ps.distance(p_hi) {
                (Some(vs), Some(ve))
            } else {
                (Some(ve), Some(vs))
            }
        }
        other_pair => other_pair,
    };
    let near_other = |target: &Brep, pt: Point3| -> Result<bool> {
        let lower = crate::query::distance_bound::face_distance_lower_bound(
            k,
            target,
            other,
            pt,
            2.0 * ctx.gap,
        )?;
        Ok(lower <= 2.0 * ctx.gap)
    };
    let touches = |target: &Brep, v: VertexId, pt: Point3| -> Result<bool> {
        let at_end = if own && ctx.seam_split {
            // the shared section lies on the seam, and is classified on the face on either side
            seam_section_end(target, pseudo, v, other)?
                || (is_shared_section(pseudo, v)?
                    && pseudo.fillet_vertex(v)?.point_class_object()
                        == Some(EntityRef::Face(other)))
        } else {
            rail_end_touches_face(target, pseudo, v, other, ctx.seam_split)?
        };
        Ok(at_end && near_other(target, pt)?)
    };
    let touch_lo = match v_lo {
        Some(v) => touches(target, v, p_lo)?,
        None => false,
    };
    let touch_hi = match v_hi {
        Some(v) => touches(target, v, p_hi)?,
        None => false,
    };
    // With no end near `other` the whole rail is bounded below: the caller's bound, over the box of
    // `other`'s trims, can be too coarse for a rail that is clear of it.
    if !touch_lo && !touch_hi && own {
        return Ok(false);
    }
    let lo_in = if touch_lo {
        let Some(t) = end_inset_clear_of(k, target, ctx, other, true)? else {
            return Ok(false);
        };
        t
    } else {
        ctx.lo
    };
    let hi_in = if touch_hi {
        let Some(t) = end_inset_clear_of(k, target, ctx, other, false)? else {
            return Ok(false);
        };
        t
    } else {
        ctx.hi
    };
    if lo_in.is_nan() || hi_in.is_nan() || lo_in >= hi_in {
        return Ok(false);
    }
    let Some(interior) = rail_pieces_with_kernel(Some(k), ctx.curve, lo_in, hi_in)? else {
        return Ok(false);
    };
    if let Some(seam) = ctx.transferred.filter(|_| ctx.orig_face == Some(other)) {
        for e in face_p4::edges(target, ctx.face, None, false, None)? {
            if e != seam && edge::faces(target, e, None)?.contains(&other) {
                return Ok(false);
            }
        }
        return clear_of_seam(k, target, seam, &interior, ctx.gap);
    }
    Ok(rail_clear_of(k, target, other, &interior, ctx.gap)?
        || clear_of_shared_edges(k, target, ctx.face, other, &interior, ctx.gap)?)
}

/// A Bézier piece of a rail: its control points in homogeneous coordinates `(w x, w y, w z,
/// w)`, each coordinate within `err` of the exact curve's, and how often it was halved.
#[derive(Debug, Clone)]
struct RailPiece {
    /// The homogeneous control points.
    h: Vec<[f64; 4]>,
    /// The bound on every coordinate's error.
    err: f64,
    /// How often it was halved.
    depth: u32,
}

/// The Bézier pieces of `curve` between its parameters `lo` and `hi` without creating a NURB.
#[cfg(test)]
fn rail_pieces(curve: &Curve, lo: f64, hi: f64) -> Result<Option<Vec<RailPiece>>> {
    rail_pieces_with_kernel(None, curve, lo, hi)
}

/// The Bézier pieces of `curve` between its parameters `lo` and `hi`: a degree-1 segment for a
/// line, or the NURB's segment extracted and decomposed by knot insertion for a B-spline or
/// conic (whose parameter is its NURB's). Each NURB coefficient goes through at most `p`
/// insertions at each end of its piece, each `alpha P + (1 - alpha) Q` within `8 u M` of exact
/// for `|P|, |Q| <= M` (as [`crate::query::distance_bound`] counts them), so every coordinate is
/// within `gamma_16(p + 1)` of the NURB's largest. `None` for a curve of another kind, without
/// its NURB, in 2D, or over an interval outside its knots.
///
/// # Errors
/// Those of making the NURB, the extraction and the decomposition.
fn rail_pieces_with_kernel(
    k: Option<&Kernel>,
    curve: &Curve,
    lo: f64,
    hi: f64,
) -> Result<Option<Vec<RailPiece>>> {
    use crate::curve::curve::CurveKind;
    use std::borrow::Cow;
    if !lo.is_finite() || !hi.is_finite() || lo >= hi {
        return Ok(None);
    }
    if let CurveKind::Line(line) = curve.kind() {
        let p0 = line.evaluate_point(lo);
        let p1 = line.evaluate_point(hi);
        let anchor = line.line_point().length();
        let scale = anchor + p0.length().max(p1.length());
        let h0 = [p0.x, p0.y, p0.z, 1.0];
        let h1 = [p1.x, p1.y, p1.z, 1.0];
        if !scale.is_finite()
            || !h0.iter().all(|v| v.is_finite())
            || !h1.iter().all(|v| v.is_finite())
        {
            return Ok(None);
        }
        let err = 4.0 * crate::nurbs::math::gamma(16) * scale;
        return Ok(Some(vec![RailPiece {
            h: vec![h0, h1],
            err,
            depth: 0,
        }]));
    }
    let base: Cow<'_, crate::nurbs::b_spline_curve::BSplineCurve> = match curve.kind() {
        CurveKind::BSpline(c) => Cow::Borrowed(c),
        CurveKind::Ellipse(c) if c.base().nurb.is_none() => {
            let Some(k) = k else {
                return Ok(None);
            };
            let mut copy = c.clone();
            if ignored(copy.make_nurb(k))?.is_none() {
                return Ok(None);
            }
            Cow::Owned(copy.base().clone())
        }
        CurveKind::Ellipse(c) => Cow::Borrowed(c.base()),
        CurveKind::Hyperbola(c) => Cow::Borrowed(&c.base),
        CurveKind::Parabola(c) => Cow::Borrowed(c.base()),
        _ => return Ok(None),
    };
    let Some(nurb) = base.nurb.as_ref() else {
        return Ok(None);
    };
    let (Some(&first), Some(&last)) = (nurb.knots().first(), nurb.knots().last()) else {
        return Ok(None);
    };
    if !(first <= lo && lo < hi && hi <= last) {
        return Ok(None);
    }
    let segment = if first < lo || hi < last {
        nurb.extract_seg(lo, hi)?
    } else {
        nurb.clone()
    };
    // a NaN would be dropped by the folds below (`f64::max`); the `NOZ` and `NOW` markers are
    // finite
    let finite = nurb
        .cpts()
        .iter()
        .all(|c| c.x.is_finite() && c.y.is_finite() && c.z.is_finite() && c.w.is_finite());
    if !finite {
        return Ok(None);
    }
    let largest = nurb
        .cpts()
        .iter()
        .flat_map(|c| {
            let w = if c.w == crate::nurbs::math::NOW {
                1.0
            } else {
                c.w
            };
            [c.x.abs(), c.y.abs(), c.z.abs(), w.abs()]
        })
        .fold(0.0_f64, f64::max);
    let err = crate::nurbs::math::gamma(16 * (nurb.degree() + 1)) * largest;
    let mut pieces = Vec::new();
    for bezier in segment.decompose_bez()? {
        let mut h = Vec::new();
        for c in bezier.cpts() {
            if c.z == crate::nurbs::math::NOZ {
                return Ok(None);
            }
            let w = if c.w == crate::nurbs::math::NOW {
                1.0
            } else {
                c.w
            };
            let point = [c.x, c.y, c.z, w];
            if !point.iter().all(|v| v.is_finite()) {
                return Ok(None);
            }
            h.push(point);
        }
        pieces.push(RailPiece { h, err, depth: 0 });
    }
    Ok(Some(pieces))
}

impl RailPiece {
    /// A ball holding the piece: a centre, and a radius at least the distance of every point of
    /// the piece from it. With positive weights the piece lies in the hull of its Euclidean
    /// control points; each computed point is within `widen` of the exact one in each
    /// coordinate (the quotient of coefficients within `err`, and its own rounding, as
    /// [`crate::query::distance_bound`] widens its boxes), so within `2 widen` in length. The
    /// centre is the middle of the points' box, the radius their farthest distance from it,
    /// rounded up, plus that. `None` where the weights are not proved positive or a value is
    /// not finite.
    fn ball(&self) -> Option<(Point3, f64)> {
        use crate::nurbs::math::gamma;
        // the folds below drop a NaN (`f64::min`, `f64::max`): none may reach them
        if !self.err.is_finite() || !self.h.iter().flatten().all(|v| v.is_finite()) {
            return None;
        }
        let w_min = self.h.iter().map(|c| c[3]).fold(f64::INFINITY, f64::min);
        if !crate::geom::certified::above(w_min - self.err, 0.0) {
            return None;
        }
        let points: Vec<[f64; 3]> = self
            .h
            .iter()
            .map(|c| [c[0] / c[3], c[1] / c[3], c[2] / c[3]])
            .collect();
        let mut lo = [f64::INFINITY; 3];
        let mut hi = [f64::NEG_INFINITY; 3];
        let mut size = 0.0_f64;
        for e in &points {
            for (axis, &v) in e.iter().enumerate() {
                size = size.max(v.abs());
                if let (Some(l), Some(u)) = (lo.get_mut(axis), hi.get_mut(axis)) {
                    *l = l.min(v);
                    *u = u.max(v);
                }
            }
        }
        let centre = Point3::new(
            0.5 * (lo[0] + hi[0]),
            0.5 * (lo[1] + hi[1]),
            0.5 * (lo[2] + hi[2]),
        );
        let mut far = 0.0_f64;
        for e in &points {
            let d = [e[0] - centre.x, e[1] - centre.y, e[2] - centre.z];
            far = far.max((d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt());
        }
        let widen = self.err * (1.0 + size) / (w_min - self.err) + gamma(2) * size;
        // the differences, squares, sum and root: within gamma_5 of the size, twice
        let radius = far * (1.0 + gamma(5)) + gamma(5) * 2.0 * size + 2.0 * widen;
        let finite = radius.is_finite() && centre.x.is_finite() && centre.y.is_finite();
        (finite && centre.z.is_finite()).then_some((centre, radius))
    }

    /// Its halves, by one de Casteljau level at the middle: each coordinate one more convex
    /// combination of its neighbours per level, within `gamma` of twice the degree plus two of
    /// the largest (as [`crate::query::distance_bound`] counts a subdivision).
    fn halves(&self) -> (Self, Self) {
        let degree = self.h.len().saturating_sub(1);
        let largest = self
            .h
            .iter()
            .flat_map(|c| c.iter().map(|v| v.abs()))
            .fold(0.0_f64, f64::max);
        let err = self.err + crate::nurbs::math::gamma(2 * degree + 2) * (largest + self.err);
        let mut work = self.h.clone();
        let mut left = Vec::new();
        let mut right = Vec::new();
        if let Some(&first) = work.first() {
            left.push(first);
        }
        if let Some(&last) = work.last() {
            right.push(last);
        }
        for level in 1..=degree {
            for i in 0..=(degree - level) {
                if let (Some(&a), Some(&b)) = (work.get(i), work.get(i + 1)) {
                    if let Some(slot) = work.get_mut(i) {
                        *slot = [
                            0.5 * (a[0] + b[0]),
                            0.5 * (a[1] + b[1]),
                            0.5 * (a[2] + b[2]),
                            0.5 * (a[3] + b[3]),
                        ];
                    }
                }
            }
            if let Some(&first) = work.first() {
                left.push(first);
            }
            if let Some(&last) = work.get(degree - level) {
                right.push(last);
            }
        }
        right.reverse();
        let depth = self.depth + 1;
        (
            Self {
                h: left,
                err,
                depth,
            },
            Self {
                h: right,
                err,
                depth,
            },
        )
    }
}

/// Whether every point of the rail's `pieces` is farther than `gap` from face `face` of
/// `target`: for a piece in the ball of centre `c` and radius `r` ([`RailPiece::ball`]), the
/// face's certified lower bound of its distance from `c`
/// ([`crate::query::distance_bound::face_distance_lower_bound`]) less `r`, rounded down, is
/// over `gap`, or the piece's halves are. At most [`RAIL_PIECES`] pieces are bounded and a
/// piece is halved at most [`RAIL_DEPTH`] times; past either the rail is not proved clear.
///
/// # Errors
/// Those of the bound; a cancellation.
fn rail_clear_of(
    k: &Kernel,
    target: &Brep,
    face: FaceId,
    pieces: &[RailPiece],
    gap: f64,
) -> Result<bool> {
    rail_clear_of_within(k, target, face, None, pieces, gap)
}

/// The UV box of `face`'s trims where the face lies on a plane or a circular cylinder: its
/// points lie inside that box there, as neither surface has a singular point a face could hold
/// inside its loops without an edge, and a face that wraps round a cylinder has its seam's
/// edge (or its two rims) span the whole period. `None` for any other surface, for trims whose
/// box is not inside the face's UV domain, or for trims that cannot be read: the face's UV
/// domain bounds it then. A face split from a larger one keeps that face's domain (each piece
/// of a cylinder split along a rim keeps the whole height, #3465), and a bound over that domain
/// is the distance to the whole surface there, the other piece's points included.
///
/// # Errors
/// Those of the face lookup; a cancellation.
fn trimmed_box(k: &Kernel, target: &mut Brep, face: FaceId) -> Result<Option<Extent2d>> {
    let record = target.face(face)?;
    let simple = match record.surface.as_ref().map(Surface::kind) {
        Some(SurfaceKind::Plane(_)) => true,
        Some(SurfaceKind::Cone(c)) => c.is_cylinder(),
        _ => false,
    };
    if !simple {
        return Ok(None);
    }
    let domain = record.uv_domain;
    let Some(found) = ignored(face_p1::calculate_uv_domain_from_uv_trim_curves(
        k, target, face, false, false, false,
    ))?
    else {
        return Ok(None);
    };
    let (lo, hi) = (found.domain.min(), found.domain.max());
    let inside = lo.x <= hi.x
        && lo.y <= hi.y
        && lo.x >= domain.min().x
        && lo.y >= domain.min().y
        && hi.x <= domain.max().x
        && hi.y <= domain.max().y;
    Ok(inside.then_some(found.domain))
}

/// [`rail_clear_of`] with `face` bounded over `uv_box`, or over its own UV domain where `None`.
///
/// # Errors
/// Those of the bound; a cancellation.
fn rail_clear_of_within(
    k: &Kernel,
    target: &Brep,
    face: FaceId,
    uv_box: Option<&Extent2d>,
    pieces: &[RailPiece],
    gap: f64,
) -> Result<bool> {
    use crate::nurbs::math::gamma;
    let mut stack: Vec<RailPiece> = pieces.iter().rev().cloned().collect();
    let mut bounded = 0;
    while let Some(piece) = stack.pop() {
        k.check_cancelled(OP)?;
        bounded += 1;
        if bounded > RAIL_PIECES {
            return Ok(false);
        }
        let Some((centre, radius)) = piece.ball() else {
            return Ok(false);
        };
        let want = (radius + gap) * (1.0 + gamma(2));
        let lower = match uv_box {
            Some(uv_box) => {
                let surface =
                    crate::topology::face::p2::surface(target, face)?.ok_or_else(|| {
                        Failure::new(OP, BlendFailure::FaceHasNoSurface)
                            .with_status(SM_ERR_NULL_POINTER)
                            .at(EntityRef::Face(face))
                            .into_error()
                    })?;
                crate::query::distance_bound::surface_distance_lower_bound(
                    k,
                    surface,
                    Some(uv_box),
                    centre,
                    want,
                )?
            }
            None => crate::query::distance_bound::face_distance_lower_bound(
                k, target, face, centre, want,
            )?,
        };
        let clear = (lower - radius) * (1.0 - gamma(1));
        if clear > gap {
            continue;
        }
        if piece.depth >= RAIL_DEPTH {
            return Ok(false);
        }
        let (left, right) = piece.halves();
        stack.push(right);
        stack.push(left);
    }
    Ok(true)
}

/// Whether `curve` is certified farther than `gap` from every boundary edge shared by `face` and
/// `other`: used when [`rail_clear_of_within`] cannot prove clearance from `other`'s untrimmed UV
/// box (for example an annular plane whose UV box covers its inner hole beneath a tangent torus,
/// or a full-circle rail whose 3D ball subdivision would exceed `RAIL_PIECES`). Since `curve` is
/// connected on `face` and starts strictly inside `face`, staying farther than `gap` from every
/// boundary edge between `face` and `other` proves it never crosses into `other`.
///
/// # Errors
/// Those of the topology lookups.
#[allow(clippy::too_many_arguments)]
fn rail_clear_of_shared_edges(
    k: &Kernel,
    target: &Brep,
    pseudo: &FilletBrep,
    rail: EdgeId,
    face: FaceId,
    other: FaceId,
    curve: &Curve,
    pieces: &[RailPiece],
    fit: f64,
    gap: f64,
    middle_interior: bool,
) -> Result<bool> {
    if !gap.is_finite() || gap < 0.0 {
        return Ok(false);
    }
    let same_plane = matches!(
        (support_of(target, face)?, support_of(target, other)?),
        (Some(a @ Support::Plane { .. }), Some(b @ Support::Plane { .. }))
            if same_analytic_support(a, b, target.tolerance())
    );
    let mut found = false;
    for e in face_p4::edges(target, face, None, false, None)? {
        if !edge::faces(target, e, None)?.contains(&other) {
            continue;
        }
        found = true;
        let Some(edge_curve) = edge::curve(target, e)? else {
            return Ok(false);
        };
        if let Some(lower) = coaxial_ellipse_distance_lower_bound(curve, edge_curve) {
            if !lower.is_nan() && lower > gap {
                continue;
            }
        }
        if same_plane {
            if let Some(lower) = pieces_clear_of_straight_edge_lower_bound(k, target, e, pieces)? {
                if !lower.is_nan() && (lower > gap || (middle_interior && lower > 0.0)) {
                    continue;
                }
            }
            if rail_on_edge(k, target, pseudo, rail, e, fit)?
                && pieces_within_straight_edge(k, target, e, pieces, gap)?
            {
                continue;
            }
        }
        return Ok(false);
    }
    Ok(found)
}

/// Certified upper bound check that every point of the rational Bézier `pieces` lies within
/// `gap` of the line of straight edge `e`.
///
/// # Errors
/// Those of the edge geometry queries.
fn pieces_within_straight_edge(
    k: &Kernel,
    target: &Brep,
    e: EdgeId,
    pieces: &[RailPiece],
    gap: f64,
) -> Result<bool> {
    use crate::nurbs::math::gamma;
    let Some(edge_curve) = edge::curve(target, e)? else {
        return Ok(false);
    };
    let ivl = edge::interval(target, e)?;
    let (t0, t1) = (ivl.min(), ivl.max());
    if !t0.is_finite() || !t1.is_finite() || t0 >= t1 {
        return Ok(false);
    }
    let Some(lin) = ignored(edge_curve.is_linear(k, CURVE_TOL, false))? else {
        return Ok(false);
    };
    if !lin.linear {
        return Ok(false);
    }
    let p0 = edge_curve.evaluate_point(k, t0)?;
    let p1 = edge_curve.evaluate_point(k, t1)?;
    let span = p1 - p0;
    let seg_len = span.length();
    if !seg_len.is_finite() || seg_len <= EFF_ZERO {
        return Ok(false);
    }
    let dir = span * (1.0 / seg_len);
    for piece in pieces {
        if !piece.err.is_finite() || !piece.h.iter().flatten().all(|v| v.is_finite()) {
            return Ok(false);
        }
        let w_min = piece.h.iter().map(|c| c[3]).fold(f64::INFINITY, f64::min);
        if !crate::geom::certified::above(w_min - piece.err, 0.0) {
            return Ok(false);
        }
        let mut size = 0.0_f64;
        for c in &piece.h {
            size = size
                .max((c[0] / c[3]).abs())
                .max((c[1] / c[3]).abs())
                .max((c[2] / c[3]).abs());
        }
        let widen = piece.err * (1.0 + size) / (w_min - piece.err) + gamma(2) * size;
        let p_scale = size.max(p0.x.abs()).max(p0.y.abs()).max(p0.z.abs());
        let err = widen + gamma(8) * (p_scale + 1.0) + CURVE_TOL;
        for c in &piece.h {
            let pt = Point3::new(c[0] / c[3], c[1] / c[3], c[2] / c[3]);
            let rel = pt - p0;
            let perp = rel - dir * rel.dot(dir);
            let dist = perp.length() + err;
            if !dist.is_finite() || dist > gap {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// Certified lower bound on the Euclidean distance between every point of the rational Bézier
/// `pieces` and a straight coplanar split edge `e`: projects every control point onto a unit
/// vector `u` orthogonal to the edge's line and checks that the whole convex hull lies strictly
/// on one side of that line. Proves clearance in O(control points) even when a long rail runs
/// parallel to a coplanar split edge closer than [`RAIL_PIECES`] ball subdivision can resolve.
///
/// # Errors
/// Those of the edge geometry queries.
fn pieces_clear_of_straight_edge_lower_bound(
    k: &Kernel,
    target: &Brep,
    e: EdgeId,
    pieces: &[RailPiece],
) -> Result<Option<f64>> {
    use crate::nurbs::math::gamma;
    let Some(edge_curve) = edge::curve(target, e)? else {
        return Ok(None);
    };
    let ivl = edge::interval(target, e)?;
    let (t0, t1) = (ivl.min(), ivl.max());
    if !t0.is_finite() || !t1.is_finite() || t0 >= t1 {
        return Ok(None);
    }
    let Some(lin) = ignored(edge_curve.is_linear(k, CURVE_TOL, false))? else {
        return Ok(None);
    };
    if !lin.linear {
        return Ok(None);
    }
    let p0 = edge_curve.evaluate_point(k, t0)?;
    let p1 = edge_curve.evaluate_point(k, t1)?;
    let span = p1 - p0;
    let seg_len = span.length();
    if !seg_len.is_finite() || seg_len <= EFF_ZERO {
        return Ok(None);
    }
    let dir = span * (1.0 / seg_len);
    let Some(first_c) = pieces.first().and_then(|p| p.h.first()) else {
        return Ok(None);
    };
    if !first_c[3].is_finite() || first_c[3] <= 0.0 {
        return Ok(None);
    }
    let witness = Point3::new(
        first_c[0] / first_c[3],
        first_c[1] / first_c[3],
        first_c[2] / first_c[3],
    );
    let w_rel = witness - p0;
    let perp = w_rel - dir * w_rel.dot(dir);
    let perp_len = perp.length();
    if !perp_len.is_finite() || perp_len <= EFF_ZERO {
        return Ok(None);
    }
    // Scale `u` down slightly by `1 / (1 + gamma(4))` so `|u| <= 1` is certified.
    let u = perp * (1.0 / (perp_len * (1.0 + gamma(4))));
    let orth_err = u.dot(dir).abs();
    if !orth_err.is_finite() {
        return Ok(None);
    }
    let line_leak = seg_len * orth_err * (1.0 + gamma(4)) + CURVE_TOL;

    let mut min_signed = f64::INFINITY;
    for piece in pieces {
        if !piece.err.is_finite() || !piece.h.iter().flatten().all(|v| v.is_finite()) {
            return Ok(None);
        }
        let w_min = piece.h.iter().map(|c| c[3]).fold(f64::INFINITY, f64::min);
        if !crate::geom::certified::above(w_min - piece.err, 0.0) {
            return Ok(None);
        }
        let mut size = 0.0_f64;
        for c in &piece.h {
            size = size
                .max((c[0] / c[3]).abs())
                .max((c[1] / c[3]).abs())
                .max((c[2] / c[3]).abs());
        }
        let widen = piece.err * (1.0 + size) / (w_min - piece.err) + gamma(2) * size;
        let p_scale = size.max(p0.x.abs()).max(p0.y.abs()).max(p0.z.abs());
        let dot_err = gamma(6) * (p_scale + 1.0);
        for c in &piece.h {
            let pt = Point3::new(c[0] / c[3], c[1] / c[3], c[2] / c[3]);
            let d = (pt - p0).dot(u) - widen - dot_err - line_leak;
            if !d.is_finite() {
                return Ok(None);
            }
            min_signed = min_signed.min(d);
        }
    }
    Ok((min_signed > 0.0).then_some(min_signed))
}

/// A 3D ellipse's certified geometric frame for [`coaxial_ellipse_distance_lower_bound`].
struct EllipseFrame {
    origin: Point3,
    axis: Vec3,
    mid_radius: f64,
    half_eccentricity: f64,
}

impl EllipseFrame {
    /// Extracts an orthonormal frame and radial band `[mid_radius - half_eccentricity,
    /// mid_radius + half_eccentricity]` for a 3D analytic [`CurveKind::Ellipse`].
    fn of(curve: &Curve) -> Option<Self> {
        use crate::curve::curve::CurveKind;
        use crate::nurbs::math::gamma;
        let CurveKind::Ellipse(ellipse) = curve.kind() else {
            return None;
        };
        if curve.dim() != 3 {
            return None;
        }
        let pos = ellipse.position();
        let (x, y) = (pos.x_axis(), pos.y_axis());
        if ![x.dot(x) - 1.0, y.dot(y) - 1.0, x.dot(y)]
            .iter()
            .all(|v| v.is_finite() && v.abs() <= gamma(4))
        {
            return None;
        }
        let axis = x.cross(y).unitize().ok()?;
        let (rx, ry) = (ellipse.x_radius().abs(), ellipse.y_radius().abs());
        let origin = pos.origin();
        if ![origin.x, origin.y, origin.z, axis.x, axis.y, axis.z, rx, ry]
            .iter()
            .all(|v| v.is_finite())
        {
            return None;
        }
        let (lo, hi) = (rx.min(ry), rx.max(ry));
        Some(Self {
            origin,
            axis,
            mid_radius: 0.5 * (lo + hi),
            half_eccentricity: 0.5 * (hi - lo),
        })
    }
}

/// A certified lower bound on `inf_{p in a, q in b} ||p - q||` for two 3D analytic ellipses (or
/// arcs thereof, since an arc is a subset of its full ellipse) whose axes are nearly coaxial.
///
/// Decomposing `b`'s centre relative to `a`'s axis as `dz * axis_a + d_perp` and tilting `b`'s
/// circle of radius `R_b` onto `axis_a` shifts every point by at most
/// `||d_perp|| + sqrt(2) * R_b * ||axis_a - s * axis_b||` (since for any unit vector `u` orthogonal
/// to `axis_b` with `c = |u . axis_a| <= tilt <= 1`, the distance to its unit projection orthogonal
/// to `axis_a` is `sqrt(2 (1 - sqrt(1 - c^2))) <= sqrt(2) c`). For the resulting coaxial circles,
/// Pythagoras and the reverse triangle inequality give `sqrt(dz^2 + (R_a - R_b)^2)`, minus both
/// eccentricity half-widths and conservative rounding (`gamma(32)` at the coordinates' scale).
fn coaxial_ellipse_distance_lower_bound(a: &Curve, b: &Curve) -> Option<f64> {
    use crate::nurbs::math::gamma;
    let fa = EllipseFrame::of(a)?;
    let fb = EllipseFrame::of(b)?;
    // Tilt the smaller circle onto the larger circle's axis for the tighter perturbation bound.
    let (primary, secondary) = if fa.mid_radius >= fb.mid_radius {
        (fa, fb)
    } else {
        (fb, fa)
    };
    let sign = if primary.axis.dot(secondary.axis) >= 0.0 {
        1.0
    } else {
        -1.0
    };
    let tilt = (primary.axis - secondary.axis * sign).length();
    if !tilt.is_finite() || tilt > 1.0 {
        return None;
    }
    let delta = secondary.origin - primary.origin;
    let dz = delta.dot(primary.axis);
    let d_perp = (delta - primary.axis * dz).length();
    let dr = (primary.mid_radius - secondary.mid_radius).abs();
    let ideal = crate::math::det::hypot(dz, dr);
    let scale = primary.origin.length()
        + secondary.origin.length()
        + primary.mid_radius
        + secondary.mid_radius;
    let rounding = gamma(32) * (1.0 + scale);
    let slack = primary.half_eccentricity
        + secondary.half_eccentricity
        + d_perp
        + std::f64::consts::SQRT_2 * secondary.mid_radius * tilt
        + rounding;
    let lower = ideal - slack;
    lower.is_finite().then_some(lower.max(0.0))
}

/// At a short straight link the two planar contacts may reach their respective
/// smooth seams in reverse order. Between these stations both contacts lie
/// on the neighbouring supports. The trace still has to pass the rail checks.
fn crossed_contacts(
    k: &Kernel,
    b: &mut Brep,
    link: &Inputs,
    picks: &[Option<Inputs>],
) -> Result<Option<[Rollover; 2]>> {
    let radius = link.offsets[0].abs();
    if link.not_circular
        || !radius.is_finite()
        || radius != link.offsets[1].abs()
        || radius <= b.tolerance()
    {
        return Ok(None);
    }
    let (Some(a), Some(z)) = (
        edge::start_vertex(b, link.edge)?,
        edge::end_vertex(b, link.edge)?,
    ) else {
        return Ok(None);
    };
    let Some(section) = planar_section(k, b, link.edge, link.faces, link.offsets)? else {
        return Ok(None);
    };
    let mut plan = [None, None];
    let mut stations = [0.; 2];
    for (station, v) in stations.iter_mut().zip([a, z]) {
        let incident = crate::topology::vertex::edges(b, v, None)?;
        if incident.len() != 3 {
            return Ok(None);
        }
        let mut neighbors = picks
            .iter()
            .flatten()
            .filter(|p| p.edge != link.edge && incident.contains(&p.edge));
        let Some(next) = neighbors.next() else {
            return Ok(None);
        };
        if neighbors.next().is_some()
            || next.not_circular
            || next.offsets.iter().any(|x| x.abs() != radius)
        {
            return Ok(None);
        }
        let Some(seam) = incident
            .into_iter()
            .find(|&e| e != next.edge && e != link.edge)
        else {
            return Ok(None);
        };
        let rail = match link.faces.map(|face| next.faces.contains(&face)) {
            [false, true] => 0,
            [true, false] => 1,
            _ => return Ok(None),
        };
        let (Some(slot), Some(&offset)) = (plan.get_mut(rail), link.offsets.get(rail)) else {
            return Ok(None);
        };
        if slot.is_some() {
            return Ok(None);
        }
        let Some(face) = next.faces.iter().copied().find(|f| !link.faces.contains(f)) else {
            return Ok(None);
        };
        let Some((true, opposite_normals)) =
            ignored(test_manifold_tangent_rollover(k, b, seam, link.tangency))?
        else {
            return Ok(None);
        };

        let Some(contact) = section.contact(rail, offset) else {
            return Ok(None);
        };
        let Ok(dir) = (contact - section.m).unitize() else {
            return Ok(None);
        };
        let Some(curve) = edge::curve(b, seam)? else {
            return Ok(None);
        };
        // On a straight seam the transverse displacement is affine in
        // distance. Intersect its trimmed chord with the contact line.
        let Some((start, end)) =
            super::straight_seam(k, curve, &edge::interval(b, seam)?, CURVE_TOL)?
        else {
            return Ok(None);
        };
        let u = (start - contact).dot(dir);
        let w = (end - contact).dot(dir);
        if !(u.min(w) < -b.tolerance() && u.max(w) > b.tolerance()) {
            return Ok(None);
        }
        let point = start + (end - start) * (u / (u - w));
        *station = (point - section.m).dot(section.d);

        let Some(surface) = crate::topology::face::p2::surface(b, face)? else {
            return Ok(None);
        };
        let signed = if opposite_normals { -offset } else { offset };
        let domain = surface.natural_uv_domain_with_nurb(k)?;
        let drop =
            surface.drop_point::<NoObject>(k, point, &domain, &DropPointOptions::default())?;
        if !drop.success {
            return Ok(None);
        }
        let rollover = Rollover {
            edge: seam,
            face,
            opposite_normals,
            prismatic_beyond: false,
            onto_edge: false,
        };
        *slot = Some((rollover, signed, drop.result_uv));
    }
    let [Some(left), Some(right)] = plan else {
        return Ok(None);
    };
    let along = (section.ends[1] - section.ends[0]).dot(section.d).signum();
    let reversed = (stations[0] - stations[1]) * along > b.tolerance();
    if left.0.face == right.0.face || !reversed {
        return Ok(None);
    }
    // Last, since it bounds the whole surface: most links keep the usual order and never need it.
    for (rollover, signed, at) in [&left, &right] {
        if !offset_proved_regular(k, b, rollover.face, *signed, *at)? {
            return Ok(None);
        }
    }
    Ok(Some([left.0, right.0]))
}

/// The piece of a rail that is the one point `p`.
fn point_piece(p: Point3) -> RailPiece {
    RailPiece {
        h: vec![[p.x, p.y, p.z, 1.]],
        err: 0.,
        depth: 0,
    }
}

/// Whether every point of `pieces` is farther than `gap` from each edge between `face` and
/// `other` ([`clear_of_seam`]). A rail that starts inside `face` and stays that far from those
/// edges does not cross into `other`. The bound over `other`'s UV box does not show this where
/// their seam runs across the box: the box then holds a part of `other`'s surface beyond the
/// seam, which lies along `face` where the two are tangent. `false` where they share no edge.
///
/// # Errors
/// Those of the topology lookups and of [`clear_of_seam`].
fn clear_of_shared_edges(
    k: &Kernel,
    target: &Brep,
    face: FaceId,
    other: FaceId,
    pieces: &[RailPiece],
    gap: f64,
) -> Result<bool> {
    let mut found = false;
    for e in face_p4::edges(target, face, None, false, None)? {
        if !edge::faces(target, e, None)?.contains(&other) {
            continue;
        }
        found = true;
        if !clear_of_seam(k, target, e, pieces, gap)? {
            return Ok(false);
        }
    }
    Ok(found)
}

/// Bound the distance to the actual trim, since the unbounded tangent
/// support stays within the fit zone long after the rail leaves the seam.
fn clear_of_seam(
    k: &Kernel,
    b: &Brep,
    seam: EdgeId,
    interior: &[RailPiece],
    gap: f64,
) -> Result<bool> {
    let Some(curve) = edge::curve(b, seam)? else {
        return Ok(false);
    };
    let iv = edge::interval(b, seam)?;
    let Some(trim) = rail_pieces_with_kernel(Some(k), curve, iv.min(), iv.max())? else {
        return Ok(false);
    };
    if interior.is_empty() || trim.is_empty() {
        return Ok(false);
    }
    let mut budget = RAIL_PIECES;
    for a in interior {
        for c in &trim {
            let mut stack = vec![(a.clone(), c.clone())];
            while let Some((p, q)) = stack.pop() {
                k.check_cancelled(OP)?;
                if budget == 0 {
                    return Ok(false);
                }
                budget -= 1;
                let (Some((x, r)), Some((y, s))) = (p.ball(), q.ball()) else {
                    return Ok(false);
                };
                if x.distance(y) * (1. - crate::nurbs::math::gamma(16)) > r + s + gap {
                    continue;
                }
                if p.depth >= RAIL_DEPTH || q.depth >= RAIL_DEPTH {
                    return Ok(false);
                }
                let (big, small) = if r > s { (p, q) } else { (q, p) };
                let (left, right) = big.halves();
                stack.push((left, small.clone()));
                stack.push((right, small));
            }
        }
    }
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::surface::surface::SurfaceKind;

    #[test]
    fn strips_are_apart_only_where_neither_reaches_the_other() {
        let at = |x: f64| Point3::new(x, 0.0, 0.0);
        let strip = |from: f64, way: f64, to: Option<f64>| Strip {
            from: at(from),
            normal: Vec3::new(way, 0.0, 0.0),
            to: to.map(at),
        };
        let gap = 1e-6;
        // the two sides of a window, one or both rolling on
        let near = strip(24.0, 1.0, None);
        assert!(strip(8.0, -1.0, Some(5.0)).apart_from(&near, gap));
        assert!(near.apart_from(&strip(8.0, -1.0, None), gap));
        // the facing sides of two windows, and the same sides of both
        let facing = strip(18.0, 1.0, Some(21.0));
        assert!(facing.apart_from(&strip(28.0, -1.0, Some(25.0)), gap));
        assert!(!facing.apart_from(&strip(23.0, -1.0, Some(20.0)), gap));
        assert!(!facing.apart_from(&strip(28.0, -1.0, None), gap));
        assert!(facing.apart_from(&near, gap));
        assert!(near.apart_from(&facing, gap));
        assert!(!strip(18.0, 1.0, None).apart_from(&near, gap));
        // no gap, and planes that are not parallel
        assert!(!strip(24.0, -1.0, None).apart_from(&near, gap));
        let mut turned = strip(8.0, -1.0, Some(5.0));
        turned.normal = Vec3::new(-0.8, 0.6, 0.0);
        assert!(!turned.apart_from(&near, gap));
    }

    #[test]
    fn a_stopped_separation_proof_returns_the_stop_before_classifying_inputs() {
        let mut k = Kernel::default();
        let mut body = crate::primitive::api_primitives::create_box(
            &mut k,
            Point3::new(0.0, 0.0, 0.0),
            10.0,
            10.0,
            10.0,
        )
        .unwrap();
        let edge = body.edges().ids().next().unwrap();
        let face = body.faces().ids().next().unwrap();
        let inputs = Inputs {
            edge,
            faces: [face, face],
            offsets: [-1.0, -1.0],
            tangency: ANG_TOL_RAD,
            not_circular: false,
            chamfer: false,
            seam_split: false,
            rides: false,
        };
        let cancelled = crate::kernel::CancelToken::new();
        cancelled.cancel();
        for (token, fuel) in [
            (cancelled, false),
            (crate::kernel::CancelToken::with_fuel(0), true),
        ] {
            k.set_cancel_token(token);
            let got = separate_rounds(
                &k,
                &mut body,
                face,
                [(&inputs, None), (&inputs, None)],
                &mut Tangency::default(),
            );
            if fuel {
                assert!(matches!(got, Err(SolidError::OutOfFuel { .. })), "{got:?}");
            } else {
                assert!(matches!(got, Err(SolidError::Cancelled { .. })), "{got:?}");
            }
        }
    }

    /// A cylinder's offset toward its axis folds past its radius, and away from it never: the
    /// bound proves the offset regular at 4.5 toward the axis of a radius 5 cylinder and away
    /// from it at 20, and not at 5.1 toward it.
    #[test]
    fn a_cylinder_s_offset_is_proved_regular_below_its_radius_only() {
        let mut k = Kernel::default();
        let b = crate::primitive::api_primitives::create_cylinder(
            &mut k,
            Point3::new(0.0, 0.0, 0.0),
            5.0,
            10.0,
        )
        .unwrap();
        let face = b
            .faces()
            .ids()
            .find(|&f| {
                matches!(
                    crate::topology::face::p2::surface(&b, f)
                        .unwrap()
                        .unwrap()
                        .kind(),
                    SurfaceKind::Cone(_)
                )
            })
            .unwrap();
        let domain = crate::topology::face::p2::uv_domain(&b, face).unwrap();
        let at = Point2::new(
            0.5 * (domain.min.x + domain.max.x),
            0.5 * (domain.min.y + domain.max.y),
        );
        let surface = crate::topology::face::p2::surface(&b, face)
            .unwrap()
            .unwrap();
        let p = surface.evaluate_point(&k, at).unwrap();
        let n = surface
            .evaluate_normal(
                &k,
                at,
                crate::nurbs::knots::Side::Left,
                crate::nurbs::knots::Side::Left,
            )
            .unwrap();
        // the offset along the normal that moves toward the axis
        let inward = if p.x * n.x + p.y * n.y > 0.0 {
            -1.0
        } else {
            1.0
        };
        assert!(offset_proved_regular(&k, &b, face, 4.5 * inward, at).unwrap());
        assert!(offset_proved_regular(&k, &b, face, -20.0 * inward, at).unwrap());
        assert!(!offset_proved_regular(&k, &b, face, 5.1 * inward, at).unwrap());
    }

    /// The NURB of the one face of a radius 5 sphere about the origin, a box of its parameters
    /// clear of its poles (the middle third of `v`, all of `u`), and the sign of the offset
    /// along the NURB's normal that moves toward the centre.
    fn sphere_net(k: &mut Kernel) -> (crate::nurbs::srf_basic::Surface, [f64; 4], f64) {
        let b = crate::primitive::api_primitives::create_sphere(k, Point3::new(0.0, 0.0, 0.0), 5.0)
            .unwrap();
        let face = b
            .faces()
            .ids()
            .find(|&f| crate::topology::face::p2::surface(&b, f).unwrap().is_some())
            .unwrap();
        let surface = crate::topology::face::p2::surface(&b, face)
            .unwrap()
            .unwrap();
        let with = crate::topology::brep::p3::with_nurb(k, surface)
            .unwrap()
            .unwrap();
        let nurb = with.gw_nurb().unwrap().clone();
        let (u0, u1) = (nurb.u_knots()[0], *nurb.u_knots().last().unwrap());
        let (v0, v1) = (nurb.v_knots()[0], *nurb.v_knots().last().unwrap());
        let third = (v1 - v0) / 3.0;
        let uv_box = [u0, u1, v0 + third, v1 - third];
        // the NURB's normal at the box's middle, against the way out of the sphere
        let at = Point2::new(0.5 * (u0 + u1), 0.5 * (v0 + v1));
        let [p, du, dv, _, _, _] = surface.evaluate_2nd_derivatives(k, at, true, true).unwrap();
        (nurb, uv_box, -p.dot(du.cross(dv)).signum())
    }

    /// A ball of radius 12 rolling inside a radius 5 sphere: both factors `1 - d / 5` are
    /// negative, so their product is positive (a product test alone passes it), and the offset
    /// is the sphere of radius 7 turned inside out. The bound refuses it, and proves 2 toward
    /// the centre and 12 away from it.
    #[test]
    fn a_sphere_s_offset_past_its_centre_is_refused() {
        let mut k = Kernel::default();
        let (nurb, uv_box, inward) = sphere_net(&mut k);
        assert!(nurb_offset_unfolded(&k, &nurb, 2.0 * inward, uv_box).unwrap());
        assert!(nurb_offset_unfolded(&k, &nurb, -12.0 * inward, uv_box).unwrap());
        assert!(!nurb_offset_unfolded(&k, &nurb, 12.0 * inward, uv_box).unwrap());
    }

    /// The fold bound's boxes halved one by one and by batches on the kernel's workers are the
    /// same boxes, and give the same answer: for offsets toward the centre of a radius 5 sphere
    /// (the nearer to it, the more boxes, until the bound no longer closes), at it and past it,
    /// where the offset folds and nothing may be proved. An answer asked again is read from the
    /// kernel's certificates, not proved again.
    #[test]
    fn the_fold_bound_is_the_same_in_batches_and_is_proved_once() {
        let mut k = Kernel::default();
        let (nurb, uv_box, inward) = sphere_net(&mut k);
        let mut most = 0;
        for depth in [2.0, 3.0, 3.5, 4.0, 4.5, 4.9, 5.0, 5.5] {
            let d = depth * inward;
            let one = nurb_offset_unfolded_counted(&k, &nurb, d, uv_box, usize::MAX).unwrap();
            let batches = nurb_offset_unfolded_counted(&k, &nurb, d, uv_box, 0).unwrap();
            assert_eq!(one, batches, "{d}");
            let unfolded = one.is_some();
            assert!(unfolded || depth > 2.0, "{d}");
            assert!(!unfolded || depth < 5.0, "{d}");
            most = most.max(one.unwrap_or(0));
            let proofs = |k: &Kernel| k.certificates.lock().unwrap().counts();
            let (hits, proved) = proofs(&k);
            for _ in 0..3 {
                let once = nurb_offset_unfolded_once(&k, &nurb, d, uv_box).unwrap();
                assert_eq!(once, unfolded, "{d}");
            }
            assert_eq!(proofs(&k), (hits + 2, proved + 1), "{d}");
        }
        assert!(most > 4 * FOLD_BATCH, "{most} boxes: no batch was full");
    }

    /// A torus of ring radius 10 and tube radius 1 offset by `t` out of its tube is the torus of
    /// tube `1 + t`, which folds at the tube's centre line (`t = -1`) and at the axis (`t = 9`)
    /// only. Neither one meridian nor the boxes prove those two or an offset past them.
    #[test]
    fn a_torus_s_offset_is_proved_regular_by_its_radii() {
        let mut k = Kernel::default();
        let b = crate::primitive::api_primitives::create_torus(
            &mut k,
            Point3::new(3.0, -4.0, 5.0),
            10.0,
            1.0,
        )
        .unwrap();
        let face = b
            .faces()
            .ids()
            .find(|&f| {
                matches!(
                    crate::topology::face::p2::surface(&b, f)
                        .unwrap()
                        .unwrap()
                        .kind(),
                    SurfaceKind::Torus(_)
                )
            })
            .unwrap();
        let domain = crate::topology::face::p2::uv_domain(&b, face).unwrap();
        let at = Point2::new(
            0.4 * domain.min.x + 0.6 * domain.max.x,
            0.4 * domain.min.y + 0.6 * domain.max.y,
        );
        let surface = crate::topology::face::p2::surface(&b, face)
            .unwrap()
            .unwrap();
        // the way out of the tube at that point, against the surface's normal
        let p = surface.evaluate_point(&k, at).unwrap() - Point3::new(3.0, -4.0, 5.0);
        let radial = (p.x * p.x + p.y * p.y).sqrt();
        let n = surface
            .evaluate_normal(&k, at, KnotSide::Left, KnotSide::Left)
            .unwrap();
        let away = (p.x * n.x + p.y * n.y) * (1.0 - 10.0 / radial) + p.z * n.z;
        let out = away.signum();
        for t in [-0.99, -0.5, 1.0, 5.0, 8.99] {
            assert!(
                offset_proved_regular(&k, &b, face, t * out, at).unwrap(),
                "{t}"
            );
        }
        for t in [-3.0, -1.0, 9.0, 12.0, f64::NAN] {
            assert!(
                !offset_proved_regular(&k, &b, face, t * out, at).unwrap(),
                "{t}"
            );
        }
    }

    /// The round of radius 0.6 on the top edge of a 1 high cylinder of radius 10 is a torus of
    /// ring 9.4 and tube 0.6, kept as a surface of revolution. One meridian proves its offset by
    /// 0.3 either way, and by 0.6 out of the tube only: 0.6 into it folds at the tube's centre
    /// line. Asked of the meridian itself, so that the boxes over the whole cannot answer for it.
    #[test]
    fn a_round_s_torus_is_proved_on_one_meridian() {
        let mut k = Kernel::default();
        let mut b = crate::primitive::api_primitives::create_cylinder(
            &mut k,
            Point3::new(0.0, 0.0, 0.0),
            10.0,
            1.0,
        )
        .unwrap();
        let rim = b
            .edges()
            .ids()
            .find(|&e| {
                edge::evaluation_curve(&b, e)
                    .unwrap()
                    .and_then(|curve| circle_of(&curve))
                    .is_some_and(|(centre, _, _)| (centre.z - 1.0).abs() < 1e-9)
            })
            .unwrap();
        crate::blend::fillet_executive::api::fillet_edges(&mut k, &mut b, &[rim], 0.6, 1, 1, 1.0)
            .unwrap();
        let face = b
            .faces()
            .ids()
            .find(|&f| {
                matches!(
                    crate::topology::face::p2::surface(&b, f)
                        .unwrap()
                        .unwrap()
                        .kind(),
                    SurfaceKind::SurfOfRevolution(_)
                        | SurfaceKind::Torus(_)
                        | SurfaceKind::BSpline(_)
                )
            })
            .unwrap();
        let surface = crate::topology::face::p2::surface(&b, face)
            .unwrap()
            .unwrap();
        let with = crate::topology::brep::p3::with_nurb(&k, surface)
            .unwrap()
            .unwrap();
        let nurb = with.gw_nurb().unwrap();
        let domain = crate::topology::face::p2::uv_domain(&b, face).unwrap();
        let uv_box = [domain.min.x, domain.max.x, domain.min.y, domain.max.y];
        let proved = |d: f64| offset_proved_on_meridian(&k, surface, nurb, d, uv_box).unwrap();
        assert!(proved(0.3) && proved(-0.3));
        assert_ne!(proved(0.6), proved(-0.6));
    }

    /// A non-finite offset, control point or knot is not proved (the enclosures' folds would
    /// drop a NaN).
    #[test]
    fn the_fold_bound_refuses_a_nan() {
        let mut k = Kernel::default();
        let (nurb, uv_box, inward) = sphere_net(&mut k);
        assert!(nurb_offset_unfolded(&k, &nurb, 2.0 * inward, uv_box).unwrap());
        assert!(!nurb_offset_unfolded(&k, &nurb, f64::NAN, uv_box).unwrap());
        let mut net = nurb.cpts();
        net[1][1].x = f64::NAN;
        let (p, q) = nurb.degrees();
        let broken = crate::nurbs::srf_basic::Surface::new(
            net,
            p,
            q,
            nurb.u_knots().to_vec(),
            nurb.v_knots().to_vec(),
        )
        .unwrap();
        assert!(!nurb_offset_unfolded(&k, &broken, 2.0 * inward, uv_box).unwrap());
    }

    /// y = t(t - 0.2) leaves the face y >= 0 at the seam but is back
    /// inside at every old stub sample. Check both parameter directions.
    #[test]
    fn a_transferred_stub_cannot_double_back_between_face_samples() {
        let ends = [Point3::new(0., 0., 0.), Point3::new(1., 0., 0.)];
        let inward = Vec3::new(0., 1., 0.);
        let mut piece = RailPiece {
            h: vec![[0., 0., 0., 1.], [0.5, -0.1, 0., 1.], [1., 0.8, 0., 1.]],
            err: 0.,
            depth: 0,
        };
        for t in [0.25, 0.5, 0.75, 1.] {
            assert!(t * (t - 0.2) > 0.);
        }
        for _ in 0..2 {
            assert!(!stub_on_inward_side(
                std::slice::from_ref(&piece),
                ends,
                inward,
                1e-4
            ));
            piece.h.reverse();
        }
        piece.h[1][1] = 0.1;
        assert!(stub_on_inward_side(&[piece], ends, inward, 1e-4));
    }

    /// A rail with a NaN control point gives no pieces, and a piece with one no ball: the
    /// control-point folds (`f64::min`, `f64::max`) would drop it and leave a finite ball.
    #[test]
    fn the_rail_certificate_refuses_a_nan() {
        use crate::nurbs::crv_basic::Curve as NlCurve;
        use crate::nurbs::math::{CPoint, NOW};
        let curve = |y: f64| {
            let pw = vec![
                CPoint::new(0.0, 0.0, 0.0, NOW),
                CPoint::new(1.0, y, 0.0, NOW),
                CPoint::new(2.0, 0.0, 0.0, NOW),
            ];
            let nl = NlCurve::new(pw, 2, vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0]).unwrap();
            Curve::from(crate::nurbs::b_spline_curve::BSplineCurve::from_nurb(
                nl, 3, false,
            ))
        };
        let pieces = rail_pieces(&curve(1.0), 0.0, 1.0).unwrap().unwrap();
        assert!(pieces.iter().all(|p| p.ball().is_some()));
        assert!(rail_pieces(&curve(f64::NAN), 0.0, 1.0).unwrap().is_none());
        let piece = RailPiece {
            h: vec![
                [0.0, 0.0, 0.0, 1.0],
                [f64::NAN, 1.0, 0.0, 1.0],
                [2.0, 0.0, 0.0, 1.0],
            ],
            err: 0.0,
            depth: 0,
        };
        assert!(piece.ball().is_none());
    }

    /// Certified lower bound between coaxial analytic circles: proves separation for the #26081
    /// rollover circle (r = 3.8948125, z = 9.77e-9) against the tangent seam circle (r = 3.895,
    /// z = 0) and refuses non-coaxial or tilted circles when their slack exceeds separation.
    #[test]
    fn coaxial_ellipse_distance_lower_bound_certifies_separation() {
        use crate::curve::ellipse::Ellipse;
        use crate::geom::axis2_placement::Axis2Placement;

        let k = Kernel::default();
        let circle = |origin: Point3, x_dir: Vec3, y_dir: Vec3, radius: f64| -> Curve {
            let frame = Axis2Placement::new(origin, x_dir, y_dir);
            Ellipse::create_canonical_circle(&k, &frame, radius, None, None)
                .unwrap()
                .into()
        };
        let seam = circle(Point3::new(0.0, 0.0, 0.0), Vec3::X, Vec3::Y, 3.895);
        let rail = circle(
            Point3::new(0.0, 0.0, 9.7656e-9),
            Vec3::X,
            Vec3::Y,
            3.8948125,
        );
        let lower = coaxial_ellipse_distance_lower_bound(&rail, &seam).unwrap();
        assert!(
            (lower - 0.0001875).abs() < 1e-10,
            "coaxial separation {lower}"
        );
        // Perpendicular circles are not coaxial: no bound returned.
        let perp = circle(Point3::new(0.0, 0.0, 0.0), Vec3::X, Vec3::Z, 3.8948125);
        assert!(coaxial_ellipse_distance_lower_bound(&perp, &seam).is_none());
        // A lateral centre shift larger than radial separation reduces the bound to 0.
        let shifted = circle(Point3::new(0.001, 0.0, 0.0), Vec3::X, Vec3::Y, 3.8948125);
        assert_eq!(
            coaxial_ellipse_distance_lower_bound(&shifted, &seam).unwrap(),
            0.0
        );
    }
}
