//! Booleans: two bodies' union, difference or intersection (`SmApiBoolean`), a list's union
//! level by level, the boolean of planar sheets on one plane (`SmApiBoolean2d`), and imprinting
//! one body's edges on another (`SmApiBooleanWithOptions(SM_BO_IMPRINT)`).
//!
//! Each takes its operands by value, as the kernel does: it edits the first and consumes the
//! second. An application that keeps its operands copies them first ([`Body::copy`]). While a
//! failure callback is installed, the operands are written before the call (`run_taking`), so a
//! failure reports them as they came in.
//!
//! **What a solid's result must be** is the caller's choice ([`Contract`], every family's). By default a
//! boolean tests its operands and its result for closure only ([`Contract::Closed`]): solid
//! operands (closed, manifold) must give a closed result, and nothing is proved, so a boolean
//! costs the boolean. [`Contract::Proved`] (the `_with` calls) also proves each operand and
//! the result valid and facing out, refuses a result it cannot prove, and keeps the proof on
//! the result for the next proved operation that takes it (#14830).

use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use solidcore::boolean::apart::{same_volume, union_if_apart, Apart};
use solidcore::boolean::api_brep::{self as sm, Boolean2dOutcome};
use solidcore::boolean::merge::MergeOptions;
use solidcore::boolean::operand_tolerances::{
    has_sunk_cylinder as kernel_has_sunk_cylinder, matched_tolerances,
    matched_tolerances_or_without_gap, sized_tolerances, CarriedEdges, CoarserTolerance,
    WithoutGap,
};
use solidcore::error::boolean::BooleanFailure;
use solidcore::error::topology::TopologyFailure;
use solidcore::error::Reason;
use solidcore::geom::a_object::BooleanOperation;
use solidcore::geom::tol::{
    brep_zone_tol_3d, skin_reach_3d, well_off_tol3d, zone_tol3d, SmallTopoType, ZONE_TOL_3D,
};
use solidcore::heal::curve_cusps::heal_curve_cusps as kernel_heal_curve_cusps;
use solidcore::kernel::{GlueCorners, Kernel};
use solidcore::mass::integrator::properties::brep_volume_default;
use solidcore::math::Point3;
use solidcore::primitive::primitive_creation::p1::Boolean2d;
use solidcore::query::boundary_points::boundary_points;
use solidcore::query::self_intersection::{
    face_boxes, find_non_adjacent_crossing, SelfIntersectionProbeOptions, DEFAULT_MAX_PAIR_TESTS,
};
use solidcore::surface::sphere::BallTurn;
use solidcore::surface::surface::{Surface, SurfaceKind};
use solidcore::topology::api_files::rebuild_native;
use solidcore::topology::brep::mirror::transform_matrix;
use solidcore::topology::brep::p2::is_manifold_solid;
use solidcore::topology::brep::p3::{
    brep_copy, brep_copy_with_source_map, collapse_proved_coincident_two_edge_faces,
};
use solidcore::topology::brep::p4::shrink_folded_faces;
use solidcore::topology::brep::p5::transform;
use solidcore::topology::brep::p9::boundary_reach_of_vertex;
use solidcore::topology::brep::validation::update_tolerances_after_boolean;
use solidcore::topology::brep::{pinched_parallel_walls, validity_failure};
use solidcore::topology::edge;
use solidcore::topology::face::p4::at_faces_between_voids;
use solidcore::topology::proto_topology::p1::CopyBrepMap;
use solidcore::Result as KernelResult;
use solidcore::{Brep, EntityRef, FaceId, SolidError};
use solidcore_convert::brep::{to_record, Unsupported};

use crate::body::{
    finish_under, finish_under_or_keep, level2, make_box, Body, Contract, Expect, Outward, Proof,
};
use crate::measure::{locate_points_beside, locate_points_with_tolerances, Located};
use crate::session::{
    combines, failed_so_far, failure_back, later_try, read_locked, run_on, run_taking,
    trying_again, BallReading,
};
use crate::{Error, OpenLoop, Order, PointLocation, Result};

mod sliver;
pub(crate) mod touching;

pub use touching::kept_so_far;

/// Which boolean.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum BooleanOp {
    /// Everything in either.
    Union,
    /// The first less the second.
    Subtract,
    /// What is in both.
    Intersect,
}

/// The complete Boolean, with main's corner identifications first. Only where it met a group of
/// definitions, and is refused or squeezed the wall between two parallel planes onto one edge or
/// corner ([`pinched_parallel_walls`]), is it made once more, examining that group's
/// continuations before separating any corner. Every other first success, empty answers and
/// stops stand unchanged. A later answer must pass the same result checks, be recordable and
/// keep its walls; without one the first answer stands as it is, a body or a refusal, as in
/// [`other_order`].
/// The snapshots do not build geometry caches or spend the first try's work budget.
fn past_glue_corners(
    k: &mut Kernel,
    operands: Vec<Brep>,
    mut run: impl FnMut(&mut Kernel, Vec<Brep>) -> KernelResult<Done>,
) -> KernelResult<Done> {
    if later_try() {
        return past_leaning_walls(k, operands, run);
    }
    // These are trial snapshots, not brep_copy: no cache building, polls, tolerance
    // preparation or new topology identities ahead of the first Boolean. A snapshot that
    // cannot be taken must never refuse an otherwise successful first try.
    let copies = operands
        .iter()
        .map(Brep::clone_for_trial_keeping_definitions)
        .collect::<KernelResult<Vec<_>>>()
        .ok();
    let own = k.contact_readings().clone();
    let corners = GlueCorners::default();
    k.set_contact_readings(own.clone().with_glue_corners(corners.clone()));
    let first = past_leaning_walls(k, operands, &mut run);
    k.set_contact_readings(own.clone());
    let stands = match &first {
        // (a body whose corners cannot be read is no finding against it)
        Ok(Done::Body(r, _)) => !pinched_parallel_walls(r).unwrap_or(false),
        Ok(Done::Empty) => true,
        Ok(Done::Refused(_)) => false,
        Err(e) => sm::stopped(e),
    };
    if !corners.had_group() || stands {
        return first;
    }
    // (a later try that runs out of its budget must not take a built body away)
    let built = matches!(&first, Ok(Done::Body(..)));
    let Some(copies) = copies else {
        return first;
    };
    let failure = failed_so_far();
    let corners = GlueCorners::separating();
    k.set_contact_readings(own.clone().with_glue_corners(corners.clone()));
    let second = trying_again(|| past_leaning_walls(k, copies, &mut run));
    k.set_contact_readings(own);
    match second {
        // `run` includes the same result contract, operand witnesses and piece checks as
        // the first try. `kept_separate` is set only for a dependency closure whose wall
        // supports prove separation, never just because two continuations run nearby.
        Ok(Done::Body(r, outward))
            if corners.kept_separate() && !pinched_parallel_walls(&r).unwrap_or(true) =>
        {
            match handed_on(k, &r) {
                Ok(true) => Ok(Done::Body(r, outward)),
                Err(e) if !built && sm::stopped(&e) => Err(e),
                Ok(false) | Err(_) => {
                    failure_back(failure);
                    first
                }
            }
        }
        Ok(Done::Empty) if corners.kept_separate() && !built => Ok(Done::Empty),
        Err(e) if !built && sm::stopped(&e) => Err(e),
        Ok(_) | Err(_) => {
            failure_back(failure);
            first
        }
    }
}

/// `run` on `operands`; where it is refused, by the kernel or by the result's own tests, and two
/// of the operands share a round wall within a hair ([`sm::leaning_walls_copies`], #36787), once
/// more on copies of them with such walls kept apart. The boolean takes the two walls as one, and
/// their rims can stand farther apart than the result may carry. Only a body that can be handed on
/// ([`handed_on`]) or a proved empty answer stands: anything else is the first refusal, which says
/// what is wrong with the operands as they were given. The same second try follows a first
/// answer that cannot be handed on, and then its own refusal stands.
/// That is a later try ([`trying_again`]): it starts no second try of another kind, and is not
/// made inside one, or the tries would multiply.
fn past_leaning_walls(
    k: &mut Kernel,
    operands: Vec<Brep>,
    mut run: impl FnMut(&mut Kernel, Vec<Brep>) -> KernelResult<Done>,
) -> KernelResult<Done> {
    if later_try() {
        return run(k, operands);
    }
    let copies = match sm::leaning_walls_copies(k, &operands.iter().collect::<Vec<_>>()) {
        Err(e) if sm::stopped(&e) => return Err(e),
        copies => copies.unwrap_or(None),
    };
    let first = run(k, operands);
    let Some(copies) = copies else {
        return first;
    };
    let unusable = match &first {
        Ok(Done::Empty) => return first,
        Ok(Done::Body(r, _)) => {
            if handed_on(k, r)? {
                return first;
            }
            true
        }
        Err(e) if sm::stopped(e) => return first,
        Ok(Done::Refused(_)) | Err(_) => false,
    };
    match trying_again(|| k.with_leaning_walls_apart(|k| run(k, copies))) {
        Ok(Done::Empty) => Ok(Done::Empty),
        Ok(Done::Body(r, outward)) if handed_on(k, &r)? => Ok(Done::Body(r, outward)),
        Err(e) if sm::stopped(&e) => Err(e),
        // (where the first try gave a body nothing can take, only this one says what is wrong)
        again if unusable => again,
        Ok(_) | Err(_) => first,
    }
}

/// Whether `body` can leave the kernel: every shell of it has faces, and it has a record. Two walls
/// a hair apart can leave a shell with nothing in it, or a solid that touches itself in a way no
/// record holds. Asked of a copy: making a record gives the body the trims it lacks.
///
/// # Errors
/// A stop of the work.
fn handed_on(k: &mut Kernel, body: &Brep) -> KernelResult<bool> {
    for shell in solidcore::topology::brep::p1::shells(k, body, None)? {
        if body.shell(shell)?.get_faceuses()?.is_empty() {
            return Ok(false);
        }
    }
    let mut copy = brep_copy(k, body)?;
    match to_record(k, &mut copy) {
        Ok(_) => Ok(true),
        Err(Unsupported::Kernel(e)) if sm::stopped(&e) => Err(e),
        Err(_) => Ok(false),
    }
}

/// [`past_glue_corners`] and [`past_leaning_walls`] of two operands.
fn pair_past_leaning_walls(
    k: &mut Kernel,
    a: Brep,
    b: Brep,
    mut run: impl FnMut(&mut Kernel, Brep, Brep) -> KernelResult<Done>,
) -> KernelResult<Done> {
    past_glue_corners(k, vec![a, b], |k, both| {
        let [a, b] = <[Brep; 2]>::try_from(both).map_err(|_| {
            SolidError::port_invariant("SmApiBoolean", "a pair of operands is not two")
        })?;
        run(k, a, b)
    })
}

/// What a call gave before it is a result.
enum Done {
    /// The result, with the proof [`finish_proved`] made on it.
    Body(Box<Brep>, Option<Outward>),
    Empty,
    Refused(Error),
}

impl crate::session::Answer for Done {
    fn refusal(&self) -> Option<Error> {
        match self {
            Done::Refused(e) => Some(e.clone()),
            _ => None,
        }
    }
}

/// The result contract of a boolean under `contract` ([`finish_under`]), solids touching along
/// an edge or at a vertex allowed; under [`Contract::Proved`] the result keeps the proof its
/// solid test made, for the next operation that takes it as an operand.
fn finished(k: &mut Kernel, r: Brep, expect: Expect, contract: Contract) -> KernelResult<Done> {
    Ok(match finish_under(k, r, expect.touching(), contract)? {
        Ok((b, outward)) => Done::Body(Box::new(b), outward),
        Err(Error::Empty) => Done::Empty,
        Err(e) => Done::Refused(e),
    })
}

/// What a boolean's result gets before the result contract checks it. First each face whose
/// B-spline surface's net doubles back on itself is shrunk to the part of the surface it uses
/// ([`shrink_folded_faces`]): a sweep round a bend tighter than its profile folds through
/// itself on the side towards the bend, and a cut that keeps only the wall's other side (its
/// fold outside the body it cuts, inside a hole or in open space) then keeps a surface that
/// does not fold. Faces whose surfaces pass are left alone. Then the tolerance update
/// ([`update_tolerances_after_boolean`]): a vertex a grazing cut left wider than the check
/// allows is centred on its edges' ends, then marginal edge/vertex, vertex/face and edge/face
/// gaps are covered by growing tolerances. Only a vertex wider than the check allows moves;
/// elsewhere tolerances only grow. Without it, the validity check of [`finished`] refuses a
/// sound result for a sub-micron gap. Either can itself fail with the kernel's error, which
/// then comes back in place of the [`Error::NotSolidBecause`] the check would have given.
/// Last, a tolerance the `coarser` operand's allows is made one the result's own allows
/// ([`CoarserTolerance::cover`]), and a zone made finer for the boolean alone is given back
/// ([`CoarserTolerance::give_back`]). A result that is no operand of a further union then gets
/// [`CarriedEdges::allow_in`].
fn after_boolean(k: &mut Kernel, r: &mut Brep, coarser: CoarserTolerance) -> KernelResult<()> {
    shrink_folded_faces(k, r)?;
    update_tolerances_after_boolean(k, r)?;
    coarser.cover(k, r)?;
    collapse_proved_coincident_two_edge_faces(k, r)?;
    coarser.give_back(k, r)
}

/// What the operands make a boolean's result: a solid when every operand is one under
/// `contract` ([`Expect::under`]). Each comes with the proof its body held
/// ([`Body::take_held`]), which [`Contract::Proved`] takes where it stands.
fn expect_of(
    k: &mut Kernel,
    operands: &mut [(Brep, Proof)],
    contract: Contract,
) -> KernelResult<Expect> {
    if contract == Contract::Proved && operands.len() >= 2 {
        let taken: Vec<(Brep, Proof)> = operands
            .iter_mut()
            .map(|(b, p)| (std::mem::take(b), std::mem::take(p)))
            .collect();
        let checked = crate::session::run_parallel(k, taken, |wk, (mut b, proof)| {
            let is_solid = Expect::under(wk, &mut b, proof, contract)? != Expect::FACES;
            Ok((b, is_solid))
        })?;
        let mut all = true;
        for ((dst_b, _), (b, is_solid)) in operands.iter_mut().zip(checked) {
            *dst_b = b;
            all &= is_solid;
        }
        return Ok(if all { Expect::SOLID } else { Expect::FACES });
    }
    let mut all = true;
    for (b, proof) in operands.iter_mut() {
        all &= Expect::under(k, b, std::mem::take(proof), contract)? != Expect::FACES;
    }
    Ok(if all { Expect::SOLID } else { Expect::FACES })
}

/// What a failure report calls the first operands.
const OPERANDS: [&str; 4] = ["a", "b", "c", "d"];

fn operands(bodies: &[Body]) -> Vec<(&'static str, &Body)> {
    bodies
        .iter()
        .enumerate()
        .map(|(n, b)| (OPERANDS.get(n).copied().unwrap_or("operand"), b))
        .collect()
}

/// Fails when a panic left an operand half-edited: it is never used again.
fn usable(call: &'static str, bodies: &[Body]) -> Result<()> {
    if bodies.iter().any(Body::is_poisoned) {
        return Err(Error::Internal(format!(
            "{call}: the body was left unfinished by an earlier panic"
        )));
    }
    Ok(())
}

/// The kernel's body taken out of `b`, leaving it empty, with the proof or template it held.
fn take(b: &Body) -> (Brep, Proof) {
    b.take_held()
}

/// Sets how the operation reads the spheres of `b`'s faces: how it takes a point's latitude
/// ([`Sphere::set_latitude_from_axis`](solidcore::surface::sphere::Sphere::set_latitude_from_axis))
/// and whether a face may grow up to a pole
/// ([`Sphere::set_poles_in`](solidcore::surface::sphere::Sphere::set_poles_in)).
fn read_balls(b: &mut Brep, reading: BallReading) -> KernelResult<()> {
    for f in b.face_list().to_vec() {
        if let Some(surface) = b.face_mut(f)?.surface.as_mut() {
            if matches!(surface.kind(), SurfaceKind::Sphere(_)) {
                if let SurfaceKind::Sphere(sphere) = surface.kind_mut() {
                    sphere.set_latitude_from_axis(reading.from_axis);
                    sphere.set_poles_in(reading.poles_in);
                }
            }
        }
    }
    Ok(())
}

/// A copy of `ball` turned about its centre by `turn`, for [`crate::session::settling_turned_balls`]:
/// the same body in the same place, its faces and edges in the same order with the attributes they
/// carry, only its poles and its seam elsewhere. `None` where `ball` is not one whole ball, a solid
/// whose only face is spherical.
///
/// # Errors
/// Those of [`Body::copy`]; the kernel's status.
pub fn turned_ball(ball: &Body, turn: BallTurn) -> Result<Option<Body>> {
    // (a body of more faces is not copied to find that out)
    if ball.lock().face_list().len() != 1 {
        return Ok(None);
    }
    let copy = ball.copy()?;
    let turned = crate::session::with_body("turned_ball", &copy, |k, b| {
        let &[face] = b.face_list() else {
            return Ok(false);
        };
        let placement = match b.face(face)?.surface.as_ref().map(Surface::kind) {
            Some(SurfaceKind::Sphere(ball)) => ball.turn_about_centre(turn),
            _ => return Ok(false),
        };
        if !is_manifold_solid(b)? {
            return Ok(false);
        }
        transform(k, b, &placement, None, false)?;
        Ok(true)
    })?;
    Ok(turned.then_some(copy))
}

/// `done` with its body's spheres read as every other body's are.
fn balls_put_back(mut done: Done) -> KernelResult<Done> {
    if let Done::Body(b, _) = &mut done {
        read_balls(b, BallReading::USUAL)?;
    }
    Ok(done)
}

fn operation(op: BooleanOp) -> BooleanOperation {
    match op {
        BooleanOp::Union => BooleanOperation::Union,
        BooleanOp::Subtract => BooleanOperation::Difference,
        BooleanOp::Intersect => BooleanOperation::Intersection,
    }
}

/// Whether `body` has a wall within `reach` of `at`: a face reads as that near, or a cube about `at`
/// that lies within `reach` of it is partly material. The cube tells where the faces do not: a joined
/// tube's chamfer can read as not there for most of its length while the body is right
/// (tangency-labs/solidcraft#39348). `false` where the cube cannot be cut.
///
/// # Errors
/// Those of [`Body::to_record`] and [`Body::face_distances_within`]; a stop of the work.
#[allow(
    clippy::float_arithmetic,
    reason = "where to put the cube and how full it came out: a question to the kernel, not a geometric quantity (docs/layers.md)"
)]
fn has_wall_within(body: &Body, at: [f64; 3], reach: f64) -> Result<bool> {
    let order = body.to_record()?.1;
    let near = body.face_distances_within(&order, &[at], reach)?;
    if near.iter().flatten().flatten().any(|d| *d <= reach) {
        return Ok(true);
    }
    // (its corners lie 0.87 of its side from its middle)
    let side = reach;
    let before = failed_so_far();
    let held = make_box(at.map(|x| x - side / 2.0), [side; 3])
        // (a question about an answer, not an operation: it is not tried again)
        .and_then(|cube| {
            let body = body.copy()?;
            trying_again(|| boolean(body, cube, BooleanOp::Intersect))
        })
        .and_then(|part| part.map_or(Ok(0.0), |p| Ok(p.mass_properties(1e-6)?.volume)));
    match held {
        Ok(volume) => {
            let share = volume / (side * side * side);
            Ok(share > 1e-3 && share < 1.0 - 1e-3)
        }
        Err(e @ (Error::Cancelled | Error::OutOfFuel { .. })) => Err(e),
        Err(_) => {
            failure_back(before);
            Ok(false)
        }
    }
}

/// The first of `points` that shows `result` is not `a` op `b` (`None`: the result is empty), where the
/// boundary of one of the two goes through the other's material or its void, clear of its boundary,
/// or that is clear of both boundaries. The result's boundary, its material or its void is known there
/// from the two alone. A point that does not lie so, or that the kernel cannot place, shows nothing.
/// Nor does one the result's boundary is known to go through where the result has a wall within
/// `reach` of it: the operation moved its wall by that little (0: only as far as
/// [`Body::locate_points`] allows for).
///
/// # Errors
/// Those of [`Body::locate_points`], and with a `reach` those of [`Body::face_distances_within`].
pub fn refuting_point(
    a: &Body,
    b: &Body,
    op: BooleanOp,
    result: Option<&Body>,
    points: &[[f64; 3]],
    reach: f64,
) -> Result<Option<[f64; 3]>> {
    let told = told_at(a, b, op, result, points)?;
    for (point, told) in points.iter().zip(told) {
        let Some((known, _)) = told.filter(|(known, found)| known != found) else {
            continue;
        };
        if let (Some(result), true, PointLocation::OnBoundary) = (result, reach > 0.0, known) {
            if has_wall_within(result, *point, reach)? {
                continue;
            }
        }
        return Ok(Some(*point));
    }
    Ok(None)
}

/// Whether every one of `points` shows that `result` is right there, as [`refuting_point`] tells it:
/// `false` too where one shows nothing (tangency-labs/solidcraft#41551, review).
///
/// # Errors
/// Those of [`Body::locate_points`].
pub fn right_at_every_point(
    a: &Body,
    b: &Body,
    op: BooleanOp,
    result: Option<&Body>,
    points: &[[f64; 3]],
) -> Result<bool> {
    let told = told_at(a, b, op, result, points)?;
    Ok(told
        .iter()
        .all(|t| t.is_some_and(|(known, found)| known == found)))
}

/// Where each of `points` is in `a` op `b` by the two alone, and where it is in `result`: `None` for
/// one that shows nothing ([`refuting_point`]).
fn told_at(
    a: &Body,
    b: &Body,
    op: BooleanOp,
    result: Option<&Body>,
    points: &[[f64; 3]],
) -> Result<Vec<Option<(PointLocation, PointLocation)>>> {
    if points.is_empty() {
        return Ok(Vec::new());
    }
    let (in_a, in_b) = (a.locate_points(points)?, b.locate_points(points)?);
    let in_result = result.map(|r| r.locate_points(points)).transpose()?;
    let at = |i: usize| {
        let (Some(Ok(of_a)), Some(Ok(of_b))) = (in_a.get(i), in_b.get(i)) else {
            return None;
        };
        // whether the result has material where each of the two does or does not
        let made = |in_a: bool, in_b: bool| match op {
            BooleanOp::Union => in_a || in_b,
            BooleanOp::Intersect => in_a && in_b,
            BooleanOp::Subtract => in_a && !in_b,
        };
        // on a boundary, the result there on either side of it
        let sides = match (material_at(*of_a), material_at(*of_b)) {
            (Some(in_a), Some(in_b)) => [made(in_a, in_b); 2],
            (None, Some(in_b)) if matches!(of_a, PointLocation::OnBoundary) => {
                [made(true, in_b), made(false, in_b)]
            }
            (Some(in_a), None) if matches!(of_b, PointLocation::OnBoundary) => {
                [made(in_a, true), made(in_a, false)]
            }
            _ => return None,
        };
        let known = match sides {
            [true, true] => PointLocation::Inside,
            [false, false] => PointLocation::Outside,
            _ => PointLocation::OnBoundary,
        };
        let found = match &in_result {
            None => PointLocation::Outside,
            Some(located) => match located.get(i) {
                Some(Ok(PointLocation::Unsure { .. }) | Err(_)) | None => return None,
                Some(Ok(found)) => *found,
            },
        };
        Some((known, found))
    };
    Ok((0..points.len()).map(at).collect())
}

/// Whether a body has material at a point located in it: `None` on its boundary, or where that is
/// not told.
const fn material_at(location: PointLocation) -> Option<bool> {
    match location {
        PointLocation::Inside => Some(true),
        PointLocation::Outside => Some(false),
        _ => None,
    }
}

/// Whether a cylinder of one of `a` and `b` lies along a flat face of the other, sunk into it by a
/// hair that a boolean of the two reads as no depth at all
/// ([`has_sunk_cylinder`](kernel_has_sunk_cylinder)). Where that boolean is refused, it may build
/// with the two told apart ([`telling_sunk_cylinders`](crate::session::telling_sunk_cylinders)).
///
/// # Errors
/// The kernel's error; [`Error::Cancelled`].
pub fn has_sunk_cylinder(a: &Body, b: &Body) -> Result<bool> {
    run_on("has_sunk_cylinder", &[("a", a), ("b", b)], |k| {
        // (a copy: the two are never locked at once, and may be one body)
        let a = read_locked(a, |a| brep_copy(k, a))?;
        read_locked(b, |b| kernel_has_sunk_cylinder(k, &a, b))
    })
}

fn result(d: Done, empty: Result<Option<Body>>) -> Result<Option<Body>> {
    match d {
        Done::Body(b, outward) => Ok(Some(Body::held(*b, outward))),
        Done::Empty => empty,
        Done::Refused(e) => Err(e),
    }
}

/// `a` op `b` (`SmApiBoolean`) under [`Contract::Closed`]: `None` when the result is empty,
/// [`Error::NotSolid`] when solid operands give a body that is not closed (solids touching
/// along an edge or at a vertex are closed). An empty difference or intersection of solids is
/// [`Error::EmptyRefuted`] where a vertex of an operand shows the result holds material.
///
/// # Errors
/// [`Error::NotSolid`]; [`Error::EmptyRefuted`]; the kernel's error.
pub fn boolean(a: Body, b: Body, op: BooleanOp) -> Result<Option<Body>> {
    boolean_with(a, b, op, Contract::Closed)
}

/// [`boolean`] under `contract`.
///
/// # Errors
/// As [`boolean`]; under [`Contract::Proved`], [`Error::NotSolidBecause`] too for a result of
/// proved solids that is not proved valid and facing out.
pub fn boolean_with(a: Body, b: Body, op: BooleanOp, contract: Contract) -> Result<Option<Body>> {
    let taken = touching::few_at_a_time(&a, &b, op, contract)?;
    touching::kept(taken, || boolean_as_one(a, b, op, contract))
}

/// [`boolean_with`] of the two bodies as they are.
fn boolean_as_one(a: Body, b: Body, op: BooleanOp, contract: Contract) -> Result<Option<Body>> {
    let both = [a, b];
    usable("SmApiBoolean", &both)?;
    // (#33616) the operation whose solids met but none of whose intersection could be
    // imprinted: refused here by that reason. Only here: inside a fillet or an offset the same
    // kernel failure stays the generic one their fallbacks act on.
    let not_imprinted = std::cell::Cell::new(None);
    let balls = crate::session::ball_reading();
    let d = run_taking("SmApiBoolean", &operands(&both), |k| {
        let [a, b] = &both;
        let mut operands = [take(a), take(b)];
        let expect = expect_of(k, &mut operands, contract)?;
        let [(mut ca, _), (mut cb, _)] = operands;
        if balls != BallReading::USUAL {
            read_balls(&mut ca, balls)?;
            read_balls(&mut cb, balls)?;
        }
        sized_tolerances(k, &mut ca, &mut cb)?;
        let (came, mut without_gap) = matched_tolerances_or_without_gap(k, &mut ca, &mut cb)?;
        let done = pair_past_leaning_walls(k, ca, cb, |k, ca, cb| {
            // (#39711) The operands for a second try, where the user combines a ball or a ring. Not
            // inside a later try of another kind, or the tries would multiply; nor where the call's
            // work is limited, or a valid first answer could be lost to the limit.
            let second_try = combines()
                && !later_try()
                && crate::fuel::limit("SmApiBoolean").is_none()
                && expect.solid()
                && (has_ball_or_ring(&ca)? || has_ball_or_ring(&cb)?);
            let (mut done, mut again) = if second_try {
                let copies = (
                    ca.clone_standing_for_self_keeping_definitions()?,
                    cb.clone_standing_for_self_keeping_definitions()?,
                );
                let (first, left) = k.with_side_pieces(false, |k| {
                    matched_pair(k, ca, cb, op, expect, contract, came)
                });
                (first, left.then_some(copies))
            } else {
                (matched_pair(k, ca, cb, op, expect, contract, came), None)
            };
            // (#37439, #7549) The gap of two planes or two rims tightened both bodies and that
            // boolean is refused, or its body is not sound: once more without it. Only a sound body
            // with every piece is taken. Not inside a later try of another kind, or the tries would
            // multiply.
            if let Some(without) = without_gap.take() {
                if expect.solid() && !later_try() && refused_or_unsound(k, &mut done)? {
                    match without_the_gap(k, without, op, expect) {
                        Ok(Some(body)) => (done, again) = (Ok(body), None),
                        Err(stop) if stop.is_cancelled() => return Err(stop),
                        Ok(None) | Err(_) => {}
                    }
                }
            }
            match again {
                Some(again) => with_pieces_joined(k, done, again, op, expect, contract, came),
                None => done,
            }
        });
        if let Err(e) = &done {
            if matches!(
                e.boolean_failure(),
                Some(BooleanFailure::IntersectionNotImprinted)
            ) {
                not_imprinted.set(Some(e.operation()));
            }
        }
        if balls != BallReading::USUAL {
            return balls_put_back(done?);
        }
        done
    });
    let d = match (d, not_imprinted.get()) {
        (Err(_), Some(operation)) => {
            return Err(Error::Refused {
                operation,
                reason: BooleanFailure::INTERSECTION_NOT_IMPRINTED,
            })
        }
        (d, _) => d?,
    };
    result(d, Ok(None))
}

/// Whether a face of `b` lies on a ball or a ring.
fn has_ball_or_ring(b: &Brep) -> KernelResult<bool> {
    for &f in b.face_list() {
        if let Some(surface) = b.face(f)?.surface.as_ref() {
            if matches!(
                surface.kind(),
                SurfaceKind::Sphere(_) | SurfaceKind::Torus(_)
            ) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Whether `b` may be `other`, such as an operand given back whole: as many faces on each kind of
/// surface, and the same volume, or one that can't be told. The kinds alone don't say it: a hollow
/// ring cut down to a sliver has a face on a ring and one on a ball too, as it had before.
fn may_be(k: &Kernel, b: &Brep, other: &Brep) -> KernelResult<bool> {
    let kinds = |body: &Brep| -> KernelResult<Vec<_>> {
        let of = |f: &_| {
            let surface = body.face(*f)?.surface.as_ref();
            Ok(surface.map(|s| std::mem::discriminant(s.kind())))
        };
        body.face_list().iter().map(of).collect()
    };
    let (mine, theirs) = (kinds(b)?, kinds(other)?);
    let count = |of: &[_], kind| of.iter().filter(|k| *k == kind).count();
    if mine.len() != theirs.len()
        || mine
            .iter()
            .any(|kind| count(&mine, kind) != count(&theirs, kind))
    {
        return Ok(false);
    }
    let volume = |body: &Brep| -> KernelResult<Option<f64>> {
        let mut copy = body.clone_standing_for_self_keeping_definitions()?;
        match brep_volume_default(k, &mut copy, 1e-8) {
            Err(e @ (SolidError::Cancelled { .. } | SolidError::OutOfFuel { .. })) => Err(e),
            volume => Ok(volume.ok().map(f64::abs)),
        }
    };
    Ok(match (volume(b)?, volume(other)?) {
        (Some(mine), Some(theirs)) => same_volume(mine, theirs),
        _ => true,
    })
}

/// Whether the kernel ran `done` to its end and refused the shape, or gave a body its own check
/// fails: not where it was stopped, or could not certify what it found.
///
/// # Errors
/// The kernel's from the check of the body, a cancellation among them.
fn refused_or_unsound(k: &mut Kernel, done: &mut KernelResult<Done>) -> KernelResult<bool> {
    Ok(match done {
        Ok(Done::Body(b, _)) => level2(k, b)?.is_some_and(|check| !check.is_valid()),
        Ok(Done::Refused(_)) => true,
        Ok(Done::Empty) => false,
        Err(e) => !e.is_unported_or_cancelled() && !e.root_cause().is_not_certified(),
    })
}

/// The boolean of [`boolean_with`] on its operands as they were before a gap between two planes
/// or two rims tightened them, where that gives a body that is proved and passes the check
/// [`refused_or_unsound`] makes of the first one, and that has every piece of the operands
/// ([`has_every_piece`]); else `None`. The refusal before it says the bodies meet, and at the wider
/// tolerance the boolean can miss a wedge that starts a hair inside the tool.
///
/// # Errors
/// The kernel's, from the matching, the boolean and the checks.
fn without_the_gap(
    k: &mut Kernel,
    operands: WithoutGap,
    op: BooleanOp,
    expect: Expect,
) -> KernelResult<Option<Done>> {
    let (a, b, came) = operands.matched(k)?;
    let (first, second) = (brep_copy(k, &a)?, brep_copy(k, &b)?);
    let mut done = matched_pair(k, a, b, op, expect, Contract::Proved, came);
    if refused_or_unsound(k, &mut done)? {
        return Ok(None);
    }
    Ok(match done? {
        Done::Body(body, outward) if has_every_piece(k, &body, &first, &second, op)? => {
            Some(Done::Body(body, outward))
        }
        Done::Body(..) | Done::Empty | Done::Refused(_) => None,
    })
}

/// How near each other the operands' tolerances take two of their points for one.
fn skin_of(k: &Kernel, a: &Brep, b: &Brep) -> f64 {
    let zone = |b: &Brep| brep_zone_tol_3d(k, b, SmallTopoType::NormalSize);
    skin_reach_3d(zone(a).max(zone(b)))
}

/// Whether `result` is `a` op `b` wherever the operands' boundaries are asked
/// ([`boundary_points`]). A point of one operand's boundary clear of the other's, by more than a
/// skin, lies on the result's boundary or on one side of it, and which one is settled by the side
/// of the other operand it lies on: a piece the boolean missed, whatever else it took, leaves some
/// on the wrong side. A point that cannot be made or located proves nothing, and the answer is no.
///
/// # Errors
/// A cancellation or a spent work budget.
fn has_every_piece(
    k: &Kernel,
    result: &Brep,
    a: &Brep,
    b: &Brep,
    op: BooleanOp,
) -> KernelResult<bool> {
    lacks_no_piece(k, (Some(result), false), a, b, op, skin_of(k, a, b))
}

/// [`has_every_piece`] of a `result` that is empty (`None`) or that `may_be_whole`, an operand
/// given back, with a `skin` of its own. Every point of a whole operand lies on the result's
/// boundary, those too that should have gone with the rest, so there that is no longer right by
/// itself.
///
/// # Errors
/// Those of [`has_every_piece`].
fn lacks_no_piece(
    k: &Kernel,
    (result, may_be_whole): (Option<&Brep>, bool),
    a: &Brep,
    b: &Brep,
    op: BooleanOp,
    skin: f64,
) -> KernelResult<bool> {
    for (of, other, tool) in [(a, b, false), (b, a, true)] {
        let points = match boundary_points(k, of, other, skin_reach_3d(skin)) {
            Ok(points) => points,
            Err(e) if e.is_cancelled() => return Err(e),
            Err(_) => return Ok(false),
        };
        let points: Vec<([f64; 3], f64)> = points.iter().map(|p| ([p.x, p.y, p.z], skin)).collect();
        let sides = locate_points_with_tolerances(k, other, &points);
        let found = result.map(|result| locate_points_with_tolerances(k, result, &points));
        let mut found = found.map(Vec::into_iter);
        for side in sides {
            let found = found.as_mut().map(Iterator::next);
            let within = match side {
                // the two boundaries meet here: no side to go by
                Ok(Located::OnBoundary) => continue,
                Ok(Located::InRegion {
                    material: Some(within),
                    ..
                }) => within,
                Ok(Located::InRegion { material: None, .. }) | Err(_) => return Ok(false),
            };
            // whether the result keeps this part of the boundary, and else the side it lies on
            let (kept, buried) = match op {
                BooleanOp::Union => (!within, true),
                BooleanOp::Intersect => (within, false),
                BooleanOp::Subtract => (within == tool, false),
            };
            let right = match found {
                // also where the result's own tolerance, wider than the operands', reaches a point
                // that lies a hair off it
                Some(Some(Ok(Located::OnBoundary))) => kept || !may_be_whole,
                Some(Some(Ok(Located::InRegion { material, .. }))) => {
                    !kept && material == Some(buried)
                }
                Some(Some(Err(_)) | None) => false,
                None => !kept && !buried,
            };
            if !right {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

/// Whether [`lacks_no_piece`] says yes of the bodies as they lie, or of copies turned together.
/// It places a point by a ray along an axis of space. A ball's cut leaves a sliver of a ring whose
/// tips lie at the ring's seam, on such an axis, and thinner there than the tolerance: the ray from
/// the seam's far side runs into a tip, and the point is read inside the sliver (#39711). Turned,
/// the ray misses it. A piece that is missing is missing either way.
///
/// # Errors
/// A cancellation or a spent work budget.
fn lacks_no_piece_either_way(
    k: &mut Kernel,
    (result, may_be_whole): (Option<&Brep>, bool),
    a: &Brep,
    b: &Brep,
    op: BooleanOp,
    skin: f64,
) -> KernelResult<bool> {
    if lacks_no_piece(k, (result, may_be_whole), a, b, op, skin)? {
        return Ok(true);
    }
    // (a turn that brings no axis near another)
    let Ok(turn) = crate::affine::rotation([0.0; 3], [1.0, 2.0, 3.0], 1.0) else {
        return Ok(false);
    };
    let mut turned = |body: &Brep| -> KernelResult<Brep> {
        let mut copy = brep_copy(k, body)?;
        transform_matrix(k, &mut copy, &turn, true)?;
        Ok(copy)
    };
    let copies = turned(a).and_then(|a| Ok((a, turned(b)?, result.map(&mut turned).transpose()?)));
    match copies {
        Ok((a, b, result)) => lacks_no_piece(k, (result.as_ref(), may_be_whole), &a, &b, op, skin),
        Err(e @ (SolidError::Cancelled { .. } | SolidError::OutOfFuel { .. })) => Err(e),
        Err(_) => Ok(false),
    }
}

/// `a` op `b` of operands whose tolerances are matched, with [`boolean_with`]'s checks of the
/// result, which goes back to the zone the operands `came` with ([`CoarserTolerance::back_to`]).
fn matched_pair(
    k: &mut Kernel,
    a: Brep,
    b: Brep,
    op: BooleanOp,
    expect: Expect,
    contract: Contract,
    came: Option<f64>,
) -> KernelResult<Done> {
    let primary_orig_slots = a
        .faces()
        .ids()
        .next_back()
        .map_or(0, |f| f.index().saturating_add(1));
    let witnesses = Witnesses::of(k, &a, &b, op, expect)?;
    let coarser = CoarserTolerance::of([&a, &b]).back_to(came);
    let carried = CarriedEdges::of([&a, &b])?;
    let held = if op == BooleanOp::Union {
        Held::of(k, &[&a, &b], expect)?
    } else {
        Held::default()
    };
    let res = if op == BooleanOp::Union {
        sm::boolean_union_constrained(k, a, b).map(|body| (body, None))
    } else {
        sm::boolean_with_empty_crossing_diagnostic(k, a, b, operation(op))
    };
    let done = finish_or_refute_empty(
        k,
        res,
        witnesses,
        expect,
        contract,
        primary_orig_slots,
        (coarser, carried),
    )
    .and_then(|d| held.refute(k, d));
    let done = match op {
        BooleanOp::Union => misplaced_as_refusal(done),
        _ => done,
    };
    done.and_then(|d| match held.operands.as_slice() {
        [a, b] => other_order(k, d, a, b, expect),
        _ => Ok(d),
    })
}

/// `first`, a boolean that left the pieces a seam cuts the crossing of two nearly touching surfaces
/// into as they were traced (#39711). The loop they make may be open, which can lose the crossing
/// without an error, so `first` is in doubt where it
/// - was refused, or is a body that is not valid ([`validity_failure`]);
/// - is empty, or may be an operand given back whole ([`may_be`]).
///
/// Then the `operands` are taken again with those pieces joined, and that body is the result where it
/// is valid and lacks no piece of theirs ([`lacks_no_piece_either_way`]). Where that fails, a
/// `first` that is empty or may be a whole operand stands only where all it leaves out is a sliver
/// a boolean's tolerances leave open ([`sliver::leaves_out_a_sliver`]). Else it is refused, as one
/// whose intersection could not be imprinted: a join tries other ways round after most other
/// errors, and would give that operand back. An empty `first` that was refused because a point of
/// an operand stands out ([`Error::EmptyRefuted`]) is empty after all where only such a sliver
/// does. Every other `first` stands, and a refusal never becomes a whole operand.
fn with_pieces_joined(
    k: &mut Kernel,
    first: KernelResult<Done>,
    (ca, cb): (Brep, Brep),
    op: BooleanOp,
    expect: Expect,
    contract: Contract,
    came: Option<f64>,
) -> KernelResult<Done> {
    let is_valid = |k: &mut Kernel, b: &Brep| -> KernelResult<bool> {
        let mut copy = b.clone_standing_for_self_keeping_definitions()?;
        match validity_failure(k, &mut copy) {
            Err(e @ (SolidError::Cancelled { .. } | SolidError::OutOfFuel { .. })) => Err(e),
            checked => Ok(matches!(checked, Ok(None))),
        }
    };
    let is_whole = |k: &Kernel, b: &Brep| -> KernelResult<bool> {
        // (a difference is never the second operand)
        Ok(may_be(k, b, &ca)? || op != BooleanOp::Subtract && may_be(k, b, &cb)?)
    };
    let lost = || {
        SolidError::boolean(
            "boolean::api_brep::boolean",
            BooleanFailure::IntersectionNotImprinted,
        )
    };
    let refuted = matches!(first, Ok(Done::Refused(Error::EmptyRefuted { .. })));
    let whole = match &first {
        Err(SolidError::Cancelled { .. } | SolidError::OutOfFuel { .. }) => return first,
        Err(_) | Ok(Done::Refused(_)) => false,
        Ok(Done::Empty) => true,
        Ok(Done::Body(b, _)) => {
            let whole = is_whole(k, b)?;
            if !whole && is_valid(k, b)? {
                return first;
            }
            whole
        }
    };
    let again_a = ca.clone_standing_for_self_keeping_definitions()?;
    let again_b = cb.clone_standing_for_self_keeping_definitions()?;
    // (their own copies: those that stand for them share what the boolean remembers of the faces
    // it splits, and points inside a ball were then placed outside it)
    let (all_a, all_b) = (brep_copy(k, &ca)?, brep_copy(k, &cb)?);
    let skin = skin_of(k, &all_a, &all_b);
    let (second, _) = k.with_side_pieces(true, |k| {
        matched_pair(k, again_a, again_b, op, expect, contract, came)
    });
    let is_right = |k: &mut Kernel, b: &Brep| -> KernelResult<bool> {
        let again = is_whole(k, b)?;
        Ok((whole || !again)
            && lacks_no_piece_either_way(k, (Some(b), again), &all_a, &all_b, op, skin)?)
    };
    match second {
        Err(SolidError::Cancelled { .. } | SolidError::OutOfFuel { .. }) => second,
        Ok(Done::Body(b, outward)) if is_valid(k, &b)? && is_right(k, &b)? => {
            Ok(Done::Body(b, outward))
        }
        Ok(Done::Empty) if matches!(first, Ok(Done::Empty)) => first,
        _ if refuted => {
            if sliver::leaves_out_a_sliver(k, None, &all_a, &all_b, op)? {
                Ok(Done::Empty)
            } else {
                first
            }
        }
        _ if whole => {
            let result = match &first {
                Ok(Done::Body(b, _)) if is_valid(k, b)? => Some(&**b),
                Ok(Done::Empty) => None,
                _ => return Err(lost()),
            };
            if sliver::leaves_out_a_sliver(k, result, &all_a, &all_b, op)? {
                first
            } else {
                Err(lost())
            }
        }
        _ => first,
    }
}

/// Union copies of two bodies under [`Contract::Closed`]. For a failed radial search at a
/// shared edge between solid operands, retry in reverse order and, if needed, with rebuilt native
/// operands. Solid operands whose union is [`Error::NotSolid`], or leaves one of the solids open
/// to the outside ([`BooleanFailure::SolidLeaks`]), are united once more in reverse order, and
/// keep that refusal unless it gives a proved solid; after a leak also unless that solid holds
/// the operands' whole boundaries ([`Held::holds_all`]). The inputs and the attributes
/// that carry their provenance are kept.
pub fn union_copies(a: &Body, b: &Body) -> Result<Option<Body>> {
    let inputs = [("a", a), ("b", b)];
    if inputs.iter().any(|(_, body)| body.is_poisoned()) {
        return Err(Error::Internal(
            "SmApiBoolean: the body was left unfinished by an earlier panic".into(),
        ));
    }
    let taken = touching::few_at_a_time(a, b, BooleanOp::Union, Contract::Closed)?;
    touching::kept(taken, || union_copies_as_one(a, b))
}

/// [`union_copies`] of the two bodies as they are.
fn union_copies_as_one(a: &Body, b: &Body) -> Result<Option<Body>> {
    let inputs = [("a", a), ("b", b)];
    let d = run_on("SmApiBoolean", &inputs, |k| {
        let (ca, source_a) = read_locked(a, |a| brep_copy_with_source_map(k, a))?;
        let (cb, source_b) = read_locked(b, |b| brep_copy_with_source_map(k, b))?;
        let mut operands = [(ca, Proof::default()), (cb, Proof::default())];
        let expect = expect_of(k, &mut operands, Contract::Closed)?;
        let [(ca, _), (cb, _)] = operands;
        let original = match union_in_either_order(k, ca, cb, (a, b), expect) {
            Err(original) => original,
            done => return done,
        };
        if !expect.solid() || !radial_sector_failure(&original) {
            return Err(crossing_in_source_faces(original, &source_a, &source_b));
        }
        drop((source_a, source_b));

        // The merge copies faces into its first operand. Its radial search can succeed in
        // the other direction at the same shared edge.
        let cb = read_locked(b, |b| brep_copy(k, b))?;
        let ca = read_locked(a, |a| brep_copy(k, a))?;
        let reverse = union_pair(k, cb, ca, expect, Contract::Proved);
        if matches!(
            reverse,
            Ok(Done::Body(..)) | Err(SolidError::Cancelled { .. } | SolidError::OutOfFuel { .. })
        ) || reverse
            .as_ref()
            .is_err_and(|e| e.root_cause().is_not_certified())
        {
            return reverse;
        }
        let constrained_forward = (|| {
            let ca = read_locked(a, |a| brep_copy(k, a))?;
            let cb = read_locked(b, |b| brep_copy(k, b))?;
            union_pair_constrained(k, ca, cb, expect, Contract::Proved)
        })();
        if matches!(
            constrained_forward,
            Ok(Done::Body(..)) | Err(SolidError::Cancelled { .. } | SolidError::OutOfFuel { .. })
        ) || constrained_forward
            .as_ref()
            .is_err_and(|e| e.root_cause().is_not_certified())
        {
            return constrained_forward;
        }
        let rebuilt_reverse = (|| {
            let cb = read_locked(b, |b| rebuild_native(k, b))?;
            let ca = read_locked(a, |a| rebuild_native(k, a))?;
            union_pair_constrained(k, cb, ca, expect, Contract::Proved)
        })();
        if matches!(
            rebuilt_reverse,
            Ok(Done::Body(..)) | Err(SolidError::Cancelled { .. } | SolidError::OutOfFuel { .. })
        ) || rebuilt_reverse
            .as_ref()
            .is_err_and(|e| e.root_cause().is_not_certified())
        {
            return rebuilt_reverse;
        }
        let rebuilt_forward = (|| {
            let ca = read_locked(a, |a| rebuild_native(k, a))?;
            let cb = read_locked(b, |b| rebuild_native(k, b))?;
            union_pair_constrained(k, ca, cb, expect, Contract::Proved)
        })();
        match rebuilt_forward {
            done @ (Ok(Done::Body(..))
            | Err(SolidError::Cancelled { .. } | SolidError::OutOfFuel { .. })) => done,
            Err(e) if e.root_cause().is_not_certified() => Err(e),
            _ => Err(diagnose_exhausted_retry(k, a, b, original)),
        }
    })?;
    result(d, Ok(None))
}

/// The union of copies of two bodies whose [`boolean`] was refused for leaving one of the solids
/// open to the outside ([`BooleanFailure::SolidLeaks`]), then in reverse order: `None` unless the
/// operands are solids and that gives a proved solid that holds their whole boundaries. The union
/// in the order given is what [`boolean`] just tried, in as much time again, so it is made only
/// where that placed a face by a rule only [`boolean`] has (`by_rule`). Where it then fails in the
/// radial search at a shared edge, the reverse is judged as in [`union_copies`], and tried by the
/// rule too. Never with rebuilt operands, as there: a join refused at once is not to be refused
/// after ten times as long (tangency-labs/solidcraft#42255).
///
/// # Errors
/// The cancellation, the session running out of fuel, and those of copying the bodies.
pub fn union_after_leak(a: &Body, b: &Body, by_rule: bool) -> Result<Option<Body>> {
    let inputs = [("a", a), ("b", b)];
    if inputs.iter().any(|(_, body)| body.is_poisoned()) {
        return Err(Error::Internal(
            "SmApiBoolean: the body was left unfinished by an earlier panic".into(),
        ));
    }
    let d = run_on("SmApiBoolean", &inputs, |k| {
        let ca = read_locked(a, |a| brep_copy(k, a))?;
        let cb = read_locked(b, |b| brep_copy(k, b))?;
        let mut operands = [(ca, Proof::default()), (cb, Proof::default())];
        let expect = expect_of(k, &mut operands, Contract::Closed)?;
        let [(mut ca, _), (mut cb, _)] = operands;
        let mut radial = false;
        if by_rule {
            match union_pair(k, ca, cb, expect, Contract::Closed) {
                done @ (Ok(Done::Body(..))
                | Err(SolidError::Cancelled { .. } | SolidError::OutOfFuel { .. })) => return done,
                Ok(Done::Empty | Done::Refused(_)) => {}
                Err(e) => radial = radial_sector_failure(&e),
            }
            ca = read_locked(a, |a| brep_copy(k, a))?;
            cb = read_locked(b, |b| brep_copy(k, b))?;
        }
        if !expect.solid() {
            return Ok(Done::Empty);
        }
        if let Some(done) = union_other_way_round(k, cb, ca, expect, !radial)? {
            return Ok(done);
        }
        if !radial {
            return Ok(Done::Empty);
        }
        let cb = read_locked(b, |b| brep_copy(k, b))?;
        let ca = read_locked(a, |a| brep_copy(k, a))?;
        match union_pair_constrained(k, cb, ca, expect, Contract::Proved) {
            done @ (Ok(Done::Body(..))
            | Err(SolidError::Cancelled { .. } | SolidError::OutOfFuel { .. })) => done,
            Ok(Done::Empty | Done::Refused(_)) | Err(_) => Ok(Done::Empty),
        }
    })?;
    result(d, Ok(None))
}

/// The union of copies of two solids in the order given, the reverse of the one refused: the body
/// it gives where that is a proved solid, `None` where it is not. After a refusal for a leak
/// (`whole`) also `None` where that body lacks a piece of an operand's boundary.
///
/// A piece of an operand can be left out in this order too, and the rest is still a closed solid:
/// a wave's crest past a box's face went, with no vertex of the plate on it. So the whole boundary
/// of both operands is asked, not their vertices alone.
fn union_other_way_round(
    k: &mut Kernel,
    b: Brep,
    a: Brep,
    expect: Expect,
    whole: bool,
) -> KernelResult<Option<Done>> {
    let (held, again) = match union_pair_held(k, b, a, expect, Contract::Proved) {
        Err(e @ (SolidError::Cancelled { .. } | SolidError::OutOfFuel { .. })) => return Err(e),
        Ok((held, again @ Done::Body(..))) => (held, again),
        _ => return Ok(None),
    };
    if let (true, Done::Body(r, _)) = (whole, &again) {
        let holds = held.holds_all(k, r)?;
        k.check_cancelled("SmApiBoolean")?;
        if !holds {
            return Ok(None);
        }
    }
    Ok(Some(again))
}

fn radial_sector_failure(error: &SolidError) -> bool {
    error.failure().is_some_and(|failure| {
        failure.operation == "boolean::merge::p2::make_faceuse"
            && matches!(
                failure.reason,
                Reason::Boolean(BooleanFailure::NoRadialEdgeUse)
            )
            && error.root_cause().failure().is_some_and(|cause| {
                matches!(
                    cause.reason,
                    Reason::Topology(TopologyFailure::NoRadialCandidate)
                )
            })
    })
}

/// A refusal from the first copy attempt names the input faces, as a refusal after retries does.
fn crossing_in_source_faces(
    error: SolidError,
    source_a: &CopyBrepMap<EntityRef>,
    source_b: &CopyBrepMap<EntityRef>,
) -> SolidError {
    let Some(&BooleanFailure::OperandSelfIntersects {
        face_a,
        face_b,
        in_other,
        at,
    }) = error.boolean_failure()
    else {
        return error;
    };
    let source = if in_other { source_b } else { source_a };
    let [Ok(Some(EntityRef::Face(face_a))), Ok(Some(EntityRef::Face(face_b)))] = [
        source.get_at(Some(EntityRef::Face(face_a))),
        source.get_at(Some(EntityRef::Face(face_b))),
    ] else {
        return SolidError::port_invariant(error.operation(), "crossing face has no original face");
    };
    let mut faces = [face_a, face_b];
    faces.sort_unstable();
    let [face_a, face_b] = faces;
    SolidError::boolean(
        error.operation(),
        BooleanFailure::OperandSelfIntersects {
            face_a,
            face_b,
            in_other,
            at,
        },
    )
}

/// A radial failure is a refusal only after the existing retries are exhausted. Read the
/// original bodies so a hit uses their operand order and face IDs, even after a reverse retry.
fn diagnose_exhausted_retry(k: &Kernel, a: &Body, b: &Body, original: SolidError) -> SolidError {
    const MAX_FOCUS_BOXES: usize = 64;
    for (body, peer, in_other) in [(a, b, false), (b, a, true)] {
        let hit = k.with_diagnostic_query(|query| {
            let mut operand = read_locked(body, |b| b.clone_for_trial_keeping_definitions())?;
            let focus = read_locked(peer, |b| face_boxes(query, b, None, MAX_FOCUS_BOXES))?;
            let options = SelfIntersectionProbeOptions::default().with_focus_boxes(focus);
            find_non_adjacent_crossing(query, &mut operand, &options)
        });
        match hit {
            Ok(Some(hit)) => {
                let [face_a, face_b] = hit.faces();
                return SolidError::boolean(
                    "boolean::api_brep::boolean",
                    BooleanFailure::OperandSelfIntersects {
                        face_a,
                        face_b,
                        in_other,
                        at: hit.point(),
                    },
                );
            }
            Err(error) if error.is_cancelled() => return error,
            Ok(None) | Err(_) => {}
        }
    }
    original
}

/// The union of `ca` with `cb`, copies of `a` and `b`; where the result's own tests refuse it, of
/// fresh copies the other way round. Both orders are tried before the walls of the two are kept
/// apart ([`past_leaning_walls`]), and again after.
fn union_in_either_order(
    k: &mut Kernel,
    mut ca: Brep,
    mut cb: Brep,
    (a, b): (&Body, &Body),
    expect: Expect,
) -> KernelResult<Done> {
    sized_tolerances(k, &mut ca, &mut cb)?;
    let came = matched_tolerances(k, &mut ca, &mut cb)?;
    pair_past_leaning_walls(k, ca, cb, |k, ca, cb| {
        let first = united(k, ca, cb, expect, Contract::Closed, came).map(|(_, done)| done);
        let leaks = first
            .as_ref()
            .is_err_and(|e| matches!(e.boolean_failure(), Some(BooleanFailure::SolidLeaks { .. })));
        if expect.solid() && (leaks || matches!(first, Ok(Done::Refused(Error::NotSolid)))) {
            // A test ray along a wall that only just misses the other operand can put one piece
            // on the wrong side in this order and on the right side in the other (#38420); so can
            // a piece that ends a rounding from the other operand's face (#29354).
            let cb = read_locked(b, |b| brep_copy(k, b))?;
            let ca = read_locked(a, |a| brep_copy(k, a))?;
            return match union_other_way_round(k, cb, ca, expect, leaks)? {
                Some(again) => Ok(again),
                None => first,
            };
        }
        let first = first?;
        if !lost_material(&first) {
            return Ok(first);
        }
        let ca = read_locked(a, |a| brep_copy(k, a))?;
        let cb = read_locked(b, |b| brep_copy(k, b))?;
        other_order(k, first, &ca, &cb, expect)
    })
}

fn union_pair(
    k: &mut Kernel,
    mut a: Brep,
    mut b: Brep,
    expect: Expect,
    contract: Contract,
) -> KernelResult<Done> {
    sized_tolerances(k, &mut a, &mut b)?;
    let came = matched_tolerances(k, &mut a, &mut b)?;
    pair_past_leaning_walls(k, a, b, |k, a, b| {
        united(k, a, b, expect, contract, came).map(|(_, done)| done)
    })
}

/// [`union_pair`] with what it held of the operands, the walls of the two never taken apart: for
/// the second tries [`past_leaning_walls`] holds, as [`united_copies`].
fn union_pair_held(
    k: &mut Kernel,
    mut a: Brep,
    mut b: Brep,
    expect: Expect,
    contract: Contract,
) -> KernelResult<(Held, Done)> {
    sized_tolerances(k, &mut a, &mut b)?;
    let came = matched_tolerances(k, &mut a, &mut b)?;
    united(k, a, b, expect, contract, came)
}

/// One union of operands whose tolerances are matched, with the result's own tests, and what was
/// held of the operands for them. The result goes back to the zone the operands `came` with
/// ([`CoarserTolerance::back_to`]).
fn united(
    k: &mut Kernel,
    a: Brep,
    b: Brep,
    expect: Expect,
    contract: Contract,
    came: Option<f64>,
) -> KernelResult<(Held, Done)> {
    let held = Held::of(k, &[&a, &b], expect)?;
    let coarser = CoarserTolerance::of([&a, &b]).back_to(came);
    let carried = CarriedEdges::of([&a, &b])?;
    let done = sm::boolean_union(k, a, b).and_then(|mut r| {
        after_boolean(k, &mut r, coarser)?;
        carried.allow_in(k, &mut r)?;
        finished(k, r, expect, contract)
    });
    let done = misplaced_as_refusal(done)?;
    let done = held.refute(k, done)?;
    Ok((held, done))
}

fn union_pair_constrained(
    k: &mut Kernel,
    mut a: Brep,
    mut b: Brep,
    expect: Expect,
    contract: Contract,
) -> KernelResult<Done> {
    sized_tolerances(k, &mut a, &mut b)?;
    let came = matched_tolerances(k, &mut a, &mut b)?;
    pair_past_leaning_walls(k, a, b, |k, a, b| {
        united_constrained(k, a, b, expect, contract, came)
    })
}

/// [`united`] as [`boolean`] takes a union (`boolean_union_constrained`).
fn united_constrained(
    k: &mut Kernel,
    a: Brep,
    b: Brep,
    expect: Expect,
    contract: Contract,
    came: Option<f64>,
) -> KernelResult<Done> {
    let held = Held::of(k, &[&a, &b], expect)?;
    let coarser = CoarserTolerance::of([&a, &b]).back_to(came);
    let carried = CarriedEdges::of([&a, &b])?;
    let done = sm::boolean_union_constrained(k, a, b).and_then(|mut r| {
        after_boolean(k, &mut r, coarser)?;
        carried.allow_in(k, &mut r)?;
        finished(k, r, expect, contract)
    });
    let done = misplaced_as_refusal(done)?;
    held.refute(k, done)
}

/// The union of `a` with `b` on copies of the two, for the second tries [`past_leaning_walls`]
/// holds: a refusal here does not itself take the walls apart, so every such try comes first.
fn united_copies(k: &mut Kernel, a: &Brep, b: &Brep, expect: Expect) -> KernelResult<Done> {
    let mut ca = brep_copy(k, a)?;
    let mut cb = brep_copy(k, b)?;
    sized_tolerances(k, &mut ca, &mut cb)?;
    let came = matched_tolerances(k, &mut ca, &mut cb)?;
    united_constrained(k, ca, cb, expect, Contract::Proved, came)
}

/// Whether a union was refused as one that lost an operand's material: one of its vertices, or a
/// separate piece put on the wrong side of the other operand ([`misplaced_as_refusal`]).
fn lost_material(done: &Done) -> bool {
    matches!(
        done,
        Done::Refused(
            Error::UnionLostMaterial { .. } | Error::LoopLeftOpen(OpenLoop::PieceMisplaced { .. })
        )
    )
}

/// `done`, a union, with the kernel's error that the result has a separate piece on the wrong side
/// (tangency-labs/solidcraft#39067) made the refusal it is, so that the union is tried the other
/// ways one that lost material is ([`other_order`], [`one_at_a_time`]): beside the flat end of a
/// ring the merge drops a sliver in one order and keeps it in the other
/// (tangency-labs/solidcraft#38669).
fn misplaced_as_refusal(done: KernelResult<Done>) -> KernelResult<Done> {
    match done {
        Err(e) => match e.boolean_failure() {
            Some(&BooleanFailure::LoopLeftOpenAcrossCut {
                misplaced: Some(at),
                ..
            }) => Ok(Done::Refused(Error::LoopLeftOpen(
                OpenLoop::PieceMisplaced {
                    at: [at.x, at.y, at.z],
                },
            ))),
            _ => Err(e),
        },
        done => done,
    }
}

/// `first`, the union of `a` with `b`. Where it was refused for losing an operand's material,
/// the union of copies the other way round: the merge copies faces into its first operand, and
/// which intersections it finds can depend on which that is (four cylinders turned half a
/// degree apart lose three of them one way and join the other). The second try is taken only
/// where it gives a body, proved valid and holding both operands' vertices; else `first` stands.
fn other_order(
    k: &mut Kernel,
    first: Done,
    a: &Brep,
    b: &Brep,
    expect: Expect,
) -> KernelResult<Done> {
    if !lost_material(&first) {
        return Ok(first);
    }
    match united_copies(k, b, a, expect) {
        done @ (Ok(Done::Body(..))
        | Err(SolidError::Cancelled { .. } | SolidError::OutOfFuel { .. })) => done,
        Ok(Done::Empty | Done::Refused(_)) | Err(_) => Ok(first),
    }
}

/// `first`, a list's union refused for losing an operand's material: the operands held for it
/// united one at a time instead, each pair in either order ([`other_order`]). The body is taken
/// only where it holds every operand's vertices; else `first` stands.
fn one_at_a_time(k: &mut Kernel, first: Done, held: &Held, expect: Expect) -> KernelResult<Done> {
    let Some((head, rest)) = held.operands.split_first() else {
        return Ok(first);
    };
    let mut made: Option<(Box<Brep>, Option<Outward>)> = None;
    for b in rest {
        let so_far = made.as_ref().map_or(head, |(r, _)| &**r);
        let step =
            united_copies(k, so_far, b, expect).and_then(|d| other_order(k, d, so_far, b, expect));
        match step {
            Ok(Done::Body(r, outward)) => made = Some((r, outward)),
            Err(e @ (SolidError::Cancelled { .. } | SolidError::OutOfFuel { .. })) => {
                return Err(e)
            }
            Ok(Done::Empty | Done::Refused(_)) | Err(_) => return Ok(first),
        }
    }
    let Some((r, outward)) = made else {
        return Ok(first);
    };
    match held.refute(k, Done::Body(r, outward))? {
        done @ Done::Body(..) => Ok(done),
        Done::Empty | Done::Refused(_) => Ok(first),
    }
}

/// Intersect copies of two bodies under [`Contract::Closed`]. For a failed radial search at a
/// shared edge between solid operands, retry in reverse order and, if needed, with rebuilt native
/// operands in both orders. The inputs and the attributes that carry their provenance are kept.
pub fn intersect_copies(a: &Body, b: &Body) -> Result<Option<Body>> {
    let inputs = [("a", a), ("b", b)];
    if inputs.iter().any(|(_, body)| body.is_poisoned()) {
        return Err(Error::Internal(
            "SmApiBoolean: the body was left unfinished by an earlier panic".into(),
        ));
    }
    let taken = touching::few_at_a_time(a, b, BooleanOp::Intersect, Contract::Closed)?;
    touching::kept(taken, || intersect_copies_as_one(a, b))
}

/// [`intersect_copies`] of the two bodies as they are.
fn intersect_copies_as_one(a: &Body, b: &Body) -> Result<Option<Body>> {
    let inputs = [("a", a), ("b", b)];
    let d = run_on("SmApiBoolean", &inputs, |k| {
        let (ca, source_a) = read_locked(a, |a| brep_copy_with_source_map(k, a))?;
        let (cb, source_b) = read_locked(b, |b| brep_copy_with_source_map(k, b))?;
        let mut operands = [(ca, Proof::default()), (cb, Proof::default())];
        let expect = expect_of(k, &mut operands, Contract::Closed)?;
        let [(ca, _), (cb, _)] = operands;
        let first = intersect_pair(k, ca, cb, expect, Contract::Closed);
        let Err(original) = first else { return first };
        if !expect.solid() || !radial_sector_failure(&original) {
            return Err(crossing_in_source_faces(original, &source_a, &source_b));
        }
        drop((source_a, source_b));

        // The merge copies faces into its first operand. Its radial search can succeed in
        // the other direction at the same shared edge, or after rebuilding native radial links.
        let cb = read_locked(b, |b| brep_copy(k, b))?;
        let ca = read_locked(a, |a| brep_copy(k, a))?;
        let reverse = intersect_pair(k, cb, ca, expect, Contract::Proved);
        if is_settled_intersect(&reverse) {
            return reverse;
        }
        let rebuilt_ab = (|| {
            let ca = read_locked(a, |a| rebuild_native(k, a))?;
            let cb = read_locked(b, |b| rebuild_native(k, b))?;
            intersect_pair(k, ca, cb, expect, Contract::Proved)
        })();
        if is_settled_intersect(&rebuilt_ab) {
            return rebuilt_ab;
        }
        let rebuilt_ba = (|| {
            let cb = read_locked(b, |b| rebuild_native(k, b))?;
            let ca = read_locked(a, |a| rebuild_native(k, a))?;
            intersect_pair(k, cb, ca, expect, Contract::Proved)
        })();
        if is_settled_intersect(&rebuilt_ba) {
            return rebuilt_ba;
        }
        Err(diagnose_exhausted_retry(k, a, b, original))
    })?;
    result(d, Ok(None))
}

fn is_settled_intersect(outcome: &KernelResult<Done>) -> bool {
    matches!(
        outcome,
        Ok(Done::Body(..) | Done::Empty)
            | Err(SolidError::Cancelled { .. } | SolidError::OutOfFuel { .. })
    ) || outcome
        .as_ref()
        .is_err_and(|e| e.root_cause().is_not_certified())
}

fn intersect_pair(
    k: &mut Kernel,
    mut a: Brep,
    mut b: Brep,
    expect: Expect,
    contract: Contract,
) -> KernelResult<Done> {
    sized_tolerances(k, &mut a, &mut b)?;
    let came = matched_tolerances(k, &mut a, &mut b)?;
    pair_past_leaning_walls(k, a, b, |k, a, b| {
        let primary_orig_slots = a
            .faces()
            .ids()
            .next_back()
            .map_or(0, |f| f.index().saturating_add(1));
        let witnesses = Witnesses::of(k, &a, &b, BooleanOp::Intersect, expect)?;
        let coarser = CoarserTolerance::of([&a, &b]).back_to(came);
        let carried = CarriedEdges::of([&a, &b])?;
        let res =
            sm::boolean_with_empty_crossing_diagnostic(k, a, b, operation(BooleanOp::Intersect));
        finish_or_refute_empty(
            k,
            res,
            witnesses,
            expect,
            contract,
            primary_orig_slots,
            (coarser, carried),
        )
    })
}

/// Finishes a Boolean result, letting operand-vertex refutation (`EmptyRefuted`) keep priority
/// both on an empty B-rep and when the kernel refused an empty result via `LoopLeftOpenAcrossCut`.
/// When the result fails the solid contract (`NotSolid` / `NotSolidBecause`), runs the bounded
/// non-adjacent self-intersection probe on the surviving original operand faces so a
/// self-intersecting operand is reported as [`Error::OperandSelfIntersects`].
fn finish_or_refute_empty(
    k: &mut Kernel,
    res: KernelResult<(Brep, Option<BooleanFailure>)>,
    mut witnesses: Witnesses,
    expect: Expect,
    contract: Contract,
    primary_orig_slots: u32,
    (coarser, carried): (CoarserTolerance, CarriedEdges),
) -> KernelResult<Done> {
    let (mut r, empty_crossing) = match res {
        Ok(r) => r,
        Err(e)
            if matches!(
                e.boolean_failure(),
                Some(BooleanFailure::LoopLeftOpenAcrossCut {
                    result_empty: true,
                    ..
                })
            ) =>
        {
            if let d @ Done::Refused(_) = witnesses.refute(k) {
                return Ok(d);
            }
            return Err(e);
        }
        Err(e) => return Err(e),
    };
    after_boolean(k, &mut r, coarser)?;
    carried.allow_in(k, &mut r)?;
    match finish_under_or_keep(k, r, expect.touching(), contract)? {
        Ok((b, outward)) => {
            if let Some(missed) = witnesses.missed(k, &b, primary_orig_slots)? {
                return Ok(Done::Refused(missed));
            }
            if let Some(at) = witnesses.first_kept(k, &b, primary_orig_slots)? {
                return Ok(Done::Refused(Error::FirstBodyKept { at }));
            }
            Ok(match witnesses.piece_lost(k, &b)? {
                Some(at) => Done::Refused(Error::PieceLost { at }),
                None => witnesses.refute_whole(k, Done::Body(Box::new(b), outward))?,
            })
        }
        Err((Error::Empty, _)) => {
            let done = witnesses.refute(k);
            if let (Done::Refused(Error::EmptyRefuted { .. }), Some(crossing)) =
                (&done, empty_crossing)
            {
                return Err(SolidError::boolean("boolean::api_brep::boolean", crossing));
            }
            Ok(done)
        }
        Err((err @ (Error::NotSolid | Error::NotSolidBecause(..)), mut refused)) => {
            let found = k.with_diagnostic_query(|query| {
                probe_not_solid_operands(query, &mut refused, primary_orig_slots, &mut witnesses)
            });
            match found {
                Ok(Some(failure)) => {
                    Err(SolidError::boolean("boolean::api_brep::boolean", failure))
                }
                Err(stop) if stop.is_cancelled() => Err(stop),
                Ok(None) | Err(_) => Ok(Done::Refused(err)),
            }
        }
        Err((err, _)) => Ok(Done::Refused(err)),
    }
}

/// Runs the bounded self-intersection probe on the surviving original faces of the primary
/// operand (and on any saved copy of the second operand held in `witnesses`) after a Boolean
/// result failed the solid contract.
fn probe_not_solid_operands(
    k: &Kernel,
    result: &mut Brep,
    primary_orig_slots: u32,
    witnesses: &mut Witnesses,
) -> KernelResult<Option<BooleanFailure>> {
    const MAX_FOCUS_BOXES: usize = 64;
    let focus_primary = match witnesses
        .0
        .first()
        .map(|w| face_boxes(k, &w.against, None, MAX_FOCUS_BOXES))
    {
        Some(Ok(boxes)) => boxes,
        Some(Err(cancel)) if cancel.is_cancelled() => return Err(cancel),
        None | Some(Err(_)) => Vec::new(),
    };
    let opts = SelfIntersectionProbeOptions::default()
        .with_max_pair_tests(DEFAULT_MAX_PAIR_TESTS)
        .with_max_face_slot(Some(primary_orig_slots))
        .with_focus_boxes(focus_primary);
    if let Some(hit) = find_non_adjacent_crossing(k, result, &opts)? {
        let [face_a, face_b] = hit.faces();
        return Ok(Some(BooleanFailure::OperandSelfIntersects {
            face_a,
            face_b,
            in_other: false,
            at: hit.point(),
        }));
    }
    // Check any saved copy of the second operand (`Subtract` holds `b` at index 0; `Intersect`
    // holds `b` at index 0 and `a` at index 1).
    for (idx, check) in witnesses.0.iter_mut().enumerate() {
        let in_other = idx == 0;
        let opts =
            SelfIntersectionProbeOptions::default().with_max_pair_tests(DEFAULT_MAX_PAIR_TESTS);
        if let Some(hit) = find_non_adjacent_crossing(k, &mut check.against, &opts)? {
            let [face_a, face_b] = hit.faces();
            return Ok(Some(BooleanFailure::OperandSelfIntersects {
                face_a,
                face_b,
                in_other,
                at: hit.point(),
            }));
        }
    }
    Ok(None)
}

/// One operand's boundary points ([`held_points`]) paired with a copy of the other
/// operand, which the boolean consumes, and the side of it (material or void) on which a
/// point proves the result is not empty.
struct WitnessCheck {
    points: Vec<([f64; 3], f64)>,
    /// How many faces, edges and vertices the operand has ([`counts`]).
    counts: [usize; 3],
    /// How many shells it has.
    shells: usize,
    against: Brep,
    material: bool,
}

/// The witness checks held across a boolean, which verify an empty answer and that no piece is
/// lost ([`Witnesses::piece_lost`]), and the second operand's vertices, which verify an
/// answer that is the first operand whole.
struct Witnesses(Vec<WitnessCheck>, Vec<([f64; 3], f64)>);

/// Up to how many points [`Witnesses::refute_whole`] asks against the result's faces before it
/// compares the volumes.
const POINTS_ASKED_FIRST: usize = 64;

/// The most vertices of an intersection that are asked whether the second operand holds them
/// whatever faces it has ([`Witnesses::first_kept`]): a box's, few enough to cost nothing.
const FEW_VERTICES: usize = 8;

impl Witnesses {
    fn of(k: &Kernel, a: &Brep, b: &Brep, op: BooleanOp, expect: Expect) -> KernelResult<Self> {
        if !expect.solid() {
            return Ok(Self(Vec::new(), Vec::new()));
        }
        let pairs: &[(&Brep, &Brep, bool)] = match op {
            BooleanOp::Union => &[],
            BooleanOp::Subtract => &[(a, b, false)],
            BooleanOp::Intersect => &[(a, b, true), (b, a, true)],
        };
        let mut held = Vec::new();
        for &(from, against, material) in pairs {
            held.push(WitnessCheck {
                points: held_points(k, from)?,
                counts: counts(from),
                shells: from.shells().ids().count(),
                against: against.clone_for_trial_keeping_definitions()?,
                material,
            });
        }
        let tool = match op {
            BooleanOp::Union => Vec::new(),
            BooleanOp::Subtract | BooleanOp::Intersect => vertices(k, b)?,
        };
        Ok(Self(held, tool))
    }

    /// Not upstream: the refusal of `result`, a difference or an intersection that holds no face
    /// but the first operand's own (their slots are those below `primary_orig_slots`; the merge
    /// gives a face it copies in or splits off a new one), where a vertex shows that the operands
    /// met and the merge took nothing of it ([`Self::tool_missed`], [`Self::leaves_tool`]). A
    /// result with any other face is not looked at, so a boolean that made one pays nothing.
    ///
    /// # Errors
    /// The kernel's error reading the result's vertices.
    fn missed(
        &self,
        k: &Kernel,
        result: &Brep,
        primary_orig_slots: u32,
    ) -> KernelResult<Option<Error>> {
        if self.1.is_empty()
            || result
                .faces()
                .ids()
                .any(|f| f.index() >= primary_orig_slots)
        {
            return Ok(None);
        }
        if let Some(at) = self.tool_missed(k, result) {
            return Ok(Some(Error::ToolMissed { at }));
        }
        let left = self.leaves_tool(k, result)?;
        Ok(left.map(|at| Error::IntersectionLeavesTool { at }))
    }

    /// Not upstream (tangency-labs/solidcraft#37976): a vertex of the second operand strictly
    /// inside the material of `result` ([`Self::missed`]). Every point of the second operand's
    /// boundary lies on the result's boundary or outside it, so such a vertex shows the
    /// operands met and the merge took none of it: a ring cut by a coil that touched its bore
    /// came back whole.
    ///
    /// A vertex that lies inside only by a skin ([`skin_reach_3d`]) shows nothing, as in
    /// [`Self::leaves_tool`]: a corner of a hole's rim that stood 2e-5 clear of the edge of the
    /// pin in it was read as inside the pin (#34750).
    fn tool_missed(&self, k: &Kernel, result: &Brep) -> Option<[f64; 3]> {
        let inside = |points: &[([f64; 3], f64)]| -> Vec<([f64; 3], f64)> {
            points
                .iter()
                .zip(locate_points_with_tolerances(k, result, points))
                .filter(|(_, l)| {
                    matches!(
                        l,
                        Ok(Located::InRegion {
                            material: Some(true),
                            ..
                        })
                    )
                })
                .map(|(&(at, tol), _)| (at, skin_reach_3d(tol)))
                .collect()
        };
        let past_a_skin = inside(&inside(&self.1));
        past_a_skin.first().map(|&(at, _)| at)
    }

    /// Not upstream (tangency-labs/solidcraft#31834): a vertex of `result`, an intersection
    /// ([`Self::missed`]), outside the second operand. The intersection holds no point outside
    /// either operand, so such a vertex shows that the merge took nothing off the first: a torus
    /// whose top a block's corner enters by a hair came back whole. The vertex is located past a
    /// skin ([`skin_reach_3d`]), which the boolean drops: an operand that stands out of the other
    /// by no more is its intersection with it.
    ///
    /// # Errors
    /// The kernel's error reading the result's vertices.
    fn leaves_tool(&self, k: &Kernel, result: &Brep) -> KernelResult<Option<[f64; 3]>> {
        // (an intersection asks its first operand's vertices for the second's material; a
        // difference, for its void)
        let Some(tool) = self.0.first().filter(|check| check.material) else {
            return Ok(None);
        };
        let points: Vec<([f64; 3], f64)> = vertices(k, result)?
            .into_iter()
            .map(|(p, tol)| (p, skin_reach_3d(tol)))
            .collect();
        Ok(points
            .iter()
            .zip(locate_points_with_tolerances(k, &tool.against, &points))
            .find(|(_, l)| {
                matches!(
                    l,
                    Ok(Located::InRegion {
                        material: Some(false),
                        ..
                    })
                )
            })
            .map(|(&(at, _), _)| at))
    }

    /// Not upstream (tangency-labs/solidcraft#31836): a vertex of `result`, a difference or an
    /// intersection that holds no face but the first operand's own (as in
    /// [`Witnesses::tool_missed`]), that lies past twice a skin ([`skin_reach_3d`]) of its
    /// tolerance on the side of the second operand the operation takes away. All of the result is
    /// on the other side or on the second operand's boundary, so such a vertex shows the operands
    /// met and the merge took none of it: a ball that touched a ring all round its hole, both its
    /// poles clear of the ring, was their intersection whole. An intersection of at most
    /// [`FEW_VERTICES`] is asked whatever its faces are: the merge can make that ball's face anew.
    /// A result that is wrong only by a thin band between two walls, at most twice the intersection
    /// tolerance deep, keeps vertices nearer than that and is let through as before. That depth is
    /// the default tolerance's also where the operands' own was lowered to tell two walls apart:
    /// a corner of a thin band is then a hair from the second operand's wall by several times its
    /// tolerance, and a corner that near proves nothing.
    ///
    /// # Errors
    /// Those of [`vertices`].
    fn first_kept(
        &self,
        k: &mut Kernel,
        result: &Brep,
        primary_orig_slots: u32,
    ) -> KernelResult<Option<[f64; 3]>> {
        // the first check of either operation holds the second operand
        let Some(check) = self.0.first() else {
            return Ok(None);
        };
        let few = check.material && result.vertex_list().len() <= FEW_VERTICES;
        if !few
            && result
                .faces()
                .ids()
                .any(|f| f.index() >= primary_orig_slots)
        {
            return Ok(None);
        }
        let points: Vec<_> = vertices(k, result)?
            .into_iter()
            .map(|(p, tol)| (p, skin_reach_3d(skin_reach_3d(tol.max(ZONE_TOL_3D)))))
            .collect();
        let taken = |k: &Kernel, against: &Brep, points: &[([f64; 3], f64)]| {
            let located = locate_points_with_tolerances(k, against, points);
            let mut off = Vec::new();
            for (&point, l) in points.iter().zip(located) {
                if matches!(l, Ok(Located::InRegion { material: Some(m), .. }) if m != check.material)
                {
                    off.push(point);
                }
            }
            off
        };
        let off = taken(k, &check.against, &points);
        if off.is_empty() {
            return Ok(None);
        }
        // The operand kept here shares what the boolean remembers of the faces it splits, and a
        // point on a ball was then placed outside it: a copy of its own is asked again.
        let own = brep_copy(k, &check.against)?;
        Ok(taken(k, &own, &off).first().map(|&(at, _)| at))
    }

    /// Not upstream (tangency-labs/solidcraft#39048): a vertex of an operand that shows that
    /// `result`, a difference or an intersection, lost a piece. A face of a solid has material on
    /// one side; a face between two void regions bounds a piece whose region the merge marked as
    /// void, which leaves the body where it is read. A bar whose end stopped 1e-5 short of a
    /// block's far side cut the block in two, and one half was marked so. Such a face alone proves
    /// nothing: it may bound a gap thinner than a tolerance. A vertex on it that lies clear of the
    /// other body, on the side the operation keeps, does. A result with no such face costs one pass
    /// over its faces for each operand asked.
    ///
    /// # Errors
    /// Those of [`at_faces_between_voids`].
    fn piece_lost(&self, k: &Kernel, result: &Brep) -> KernelResult<Option<[f64; 3]>> {
        for check in &self.0 {
            let points: Vec<(Point3, f64)> = check
                .points
                .iter()
                .map(|&([x, y, z], tol)| (Point3::new(x, y, z), tol))
                .collect();
            let on_lost: Vec<([f64; 3], f64)> = at_faces_between_voids(result, &points)?
                .into_iter()
                .map(|(p, tol)| ([p.x, p.y, p.z], skin_reach_3d(tol)))
                .collect();
            if on_lost.is_empty() {
                continue;
            }
            let located = locate_points_with_tolerances(k, &check.against, &on_lost);
            if let Some((&(at, _), _)) = on_lost.iter().zip(located).find(|(_, l)| {
                matches!(l, Ok(Located::InRegion { material: Some(m), .. }) if *m == check.material)
            }) {
                return Ok(Some(at));
            }
        }
        Ok(None)
    }

    fn refute(self, k: &Kernel) -> Done {
        for check in &self.0 {
            let located = locate_points_with_tolerances(k, &check.against, &check.points);
            let on_its_side = |l: &std::result::Result<Located, _>| matches!(l, Ok(Located::InRegion { material: Some(m), .. }) if *m == check.material);
            if let Some((&(at, _), _)) = check
                .points
                .iter()
                .zip(located)
                .find(|(_, l)| on_its_side(l))
            {
                return Done::Refused(Error::EmptyRefuted { at });
            }
        }
        Done::Empty
    }

    /// Not upstream (#37969): `done` as it is, or [`Error::IntersectionKeptOutside`] for an
    /// intersection that came back as a whole operand though part of that operand lies outside
    /// the other: a point of its boundary in the other's void is in no intersection. An
    /// intersection of the operands was missed, and every face of one was taken for inside
    /// (two cylinders overlapping by a hair, the tube and ball of #35905). Only a result with at
    /// least as many faces, edges and vertices as the operand (more where a wall came back
    /// split), and as many shells, can be it whole, so others cost nothing. Nor is a result
    /// with another volume than the operand's it whole ([`hold_the_same`]): the kernel can read a
    /// point behind a wall of a very small body as outside it, and a right answer there keeps
    /// that point (a cube held against a tiny tube's chamfer).
    ///
    /// Reading a point can take a ray along the whole of a long wall, and a volume takes a pass
    /// over every face, so a result that lost a vertex of the operand is let through before either
    /// ([`can_be_whole`]).
    ///
    /// # Errors
    /// A cancellation or a spent work budget.
    fn refute_whole(&self, k: &mut Kernel, done: Done) -> KernelResult<Done> {
        let Done::Body(result, outward) = done else {
            return Ok(done);
        };
        let of_result = counts(&result);
        for (n, check) in self.0.iter().enumerate().filter(|(_, c)| {
            c.material
                && c.shells == result.shells().ids().count()
                && c.counts.iter().zip(of_result).all(|(&of, r)| r >= of)
        }) {
            // (the vertices come first among the points, [`held_points`])
            let [_, _, vertices] = check.counts;
            if !can_be_whole(k, &result, check.points.get(..vertices).unwrap_or_default())? {
                continue;
            }
            #[cfg(test)]
            tests::asked(0);
            // Well outside only: an operand that comes out by about its tolerance can be within
            // that of the right result.
            let wide: Vec<([f64; 3], f64)> = check
                .points
                .iter()
                .map(|&(p, tol)| (p, well_off_tol3d(tol)))
                .collect();
            let outside: Vec<(Point3, f64)> = check
                .points
                .iter()
                .zip(locate_points_beside(k, &check.against, &wide)?)
                .filter(|(_, l)| {
                    matches!(
                        l,
                        Ok(Located::InRegion {
                            material: Some(false),
                            ..
                        })
                    )
                })
                .map(|(&(p, tol), _)| (p.into(), tol))
                .collect();
            if outside.is_empty() {
                continue;
            }
            // (the operand itself is what the other check is held against)
            let operand = self.0.iter().enumerate().find(|(m, _)| *m != n);
            let another_volume = || match operand {
                Some((_, c)) => hold_the_same(k, &result, &c.against).map(|same| !same),
                None => Ok(false),
            };
            // Whichever costs less is asked first: two volumes cost far less than hundreds of
            // points against hundreds of faces, and more than a small body's few points.
            let volumes_first = outside.len() > POINTS_ASKED_FIRST;
            if volumes_first && another_volume()? {
                continue;
            }
            // Kept is a point on a face of the result: a right result can have as many faces,
            // edges and vertices as the operand (a ring round a chamfered end), and none of the
            // operand's points outside the other. A read that fails is no evidence.
            if let Ok(Some(i)) = sm::first_on_boundary(k, &result, &outside) {
                if !volumes_first && another_volume()? {
                    continue;
                }
                if let Some((at, _)) = outside.get(i) {
                    return Ok(Done::Refused(Error::IntersectionKeptOutside {
                        at: [at.x, at.y, at.z],
                    }));
                }
            }
        }
        Ok(Done::Body(result, outward))
    }
}

/// Not upstream: whether `result` can be the operand with `vertices` whole: `false` only where
/// one of them lies well off every face of it ([`sm::can_hold_all`]). The faces of an operand that
/// comes back whole are where they were, so its vertices still lie on them. The vertices
/// themselves need not be there: the merge deletes an edge it does not need between two faces of
/// one surface, and a vertex a grazing cut left wide is moved to the middle of its edges' ends
/// ([`after_boolean`]).
///
/// # Errors
/// A cancellation; a read of the B-rep.
fn can_be_whole(k: &Kernel, result: &Brep, vertices: &[([f64; 3], f64)]) -> KernelResult<bool> {
    #[cfg(test)]
    tests::asked(2);
    let vertices: Vec<(Point3, f64)> = vertices
        .iter()
        .map(|&(p, tol)| (p.into(), well_off_tol3d(tol)))
        .collect();
    sm::can_hold_all(k, result, &vertices)
}

/// Not upstream (#35905): the vertices of a union's solid operands, and the middles of their
/// closed edges (#37969), which its result must hold.
/// A vertex lies on its operand's boundary, so it lies in the union's material or on its
/// boundary, never in its void: where the result locates one in a void region past the
/// point's tolerance (the same test, and the same tolerances, as [`Witnesses`]), the result
/// has lost material of that operand, and an intersection of the operands was missed (a tube
/// whose end lay on a ball came back as the ball alone). Such a result is refused, never
/// returned. Empty for operands that are not all solids.
///
/// A vertex that also lies on another operand's boundary (located there with the same
/// tolerances) is no witness: there the two operands' faces meet or lie on each other, the
/// union rebuilds the boundary from both, and the vertex can end inside the result's material
/// where no vertex of the result is left, located only by the classifier's ray from a point on
/// geometry both operands shared. A pocket filled with a body whose walls are the pocket's
/// own walls came back whole, its volume the operands' less their common part to 1e-11 mm^3,
/// with the seam vertex of two of the pocket's walls located in the result's void, over 1.2 mm
/// from any face (#20515's run-on of a round across an arched pocket). A lost operand keeps
/// points clear of the other operand, as the tube's far end was; a cylinder whose seam, with
/// both its vertices, lies on the other operand keeps the far side of its rims (#37969).
///
/// Nor does a vertex alone prove a loss where it lies outside the result by no more than a skin
/// ([`skin_reach_3d`]). The boolean takes a wall that parts from another by so little as lying on
/// it, and drops the skin between them: a coil inside a rod, 2e-5 past its wall, joins to the rod,
/// its volume right to that skin. There the whole boundary is asked ([`Held::holds_all`]).
#[derive(Default)]
struct Held {
    /// Each point ([`held_points`]), its 3D zone tolerance, and the operand it is of.
    points: Vec<([f64; 3], f64, usize)>,
    /// Copies of the operands, which the boolean consumes.
    operands: Vec<Brep>,
}

impl Held {
    fn of(k: &mut Kernel, operands: &[&Brep], expect: Expect) -> KernelResult<Self> {
        let mut held = Self::default();
        if expect.solid() {
            for (i, b) in operands.iter().enumerate() {
                held.points
                    .extend(held_points(k, b)?.into_iter().map(|(p, tol)| (p, tol, i)));
                held.operands.push(brep_copy(k, b)?);
            }
        }
        Ok(held)
    }

    /// Whether the point `at` (tolerance `tol`) of operand `of` lies on another operand's
    /// boundary.
    fn on_another(&self, k: &Kernel, at: [f64; 3], tol: f64, of: usize) -> bool {
        self.operands.iter().enumerate().any(|(j, b)| {
            j != of
                && matches!(
                    locate_points_with_tolerances(k, b, &[(at, tol)]).first(),
                    Some(Ok(Located::OnBoundary))
                )
        })
    }

    /// Whether the vertex `at` (tolerance `tol`), located in `result`'s void, is no proof by itself
    /// that material was lost: it lies within a skin of the result's boundary.
    fn in_doubt(k: &Kernel, result: &Brep, at: [f64; 3], tol: f64) -> bool {
        matches!(
            locate_points_with_tolerances(k, result, &[(at, skin_reach_3d(tol))]).first(),
            Some(Ok(Located::OnBoundary))
        )
    }

    /// Whether `result` holds every operand to within a skin, asked of the whole boundaries
    /// ([`boundary_points`]): no point of an operand's lies in the result's void, and none of the
    /// result's lies in an operand's material, where a union has no boundary (the walls of a notch
    /// a lost bar crosses, though each edge of the bar has its middle in the block). A point that
    /// cannot be made or located is no such proof.
    ///
    /// # Errors
    /// A cancellation or a spent work budget.
    fn holds_all(&self, k: &Kernel, result: &Brep) -> KernelResult<bool> {
        for b in &self.operands {
            let skin = skin_reach_3d(brep_zone_tol_3d(k, b, SmallTopoType::NormalSize));
            for (of, against, material) in [(b, result, true), (result, b, false)] {
                let points = match boundary_points(k, of, against, skin_reach_3d(skin)) {
                    Ok(points) => points,
                    Err(e) if e.is_cancelled() => return Err(e),
                    Err(_) => return Ok(false),
                };
                let points: Vec<([f64; 3], f64)> =
                    points.iter().map(|p| ([p.x, p.y, p.z], skin)).collect();
                let right = locate_points_with_tolerances(k, against, &points)
                    .into_iter()
                    .all(|l| match l {
                        Ok(Located::OnBoundary) => true,
                        Ok(Located::InRegion { material: m, .. }) => m == Some(material),
                        Err(_) => false,
                    });
                if !right {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }

    /// `done` as it is, or [`Error::UnionLostMaterial`] for a result that leaves a point of an
    /// operand, clear of the other operands' boundaries, on nothing but faces with void on both
    /// sides (#37969: a whole cylinder kept so, with the volume of the other), or in its void,
    /// unless that point is [`Held::in_doubt`] and the result [`Held::holds_all`].
    ///
    /// # Errors
    /// Those of [`Held::holds_all`].
    fn refute(&self, k: &mut Kernel, done: Done) -> KernelResult<Done> {
        let Done::Body(result, outward) = done else {
            return Ok(done);
        };
        let points: Vec<([f64; 3], f64)> =
            self.points.iter().map(|&(p, tol, _)| (p, tol)).collect();
        // A point the result has a vertex at is on its boundary, and is not located again. Most of
        // a large tool's are.
        let kept = vertex_places(&result)?;
        let is_kept: Vec<bool> = points
            .iter()
            .map(|&(p, _)| kept.contains(&place(p)))
            .collect();
        let asked: Vec<([f64; 3], f64)> = points
            .iter()
            .zip(&is_kept)
            .filter(|(_, &kept)| !kept)
            .map(|(&point, _)| point)
            .collect();
        let mut answers = locate_points_beside(k, &result, &asked)?.into_iter();
        let located = is_kept.iter().map_while(|&kept| {
            if kept {
                Some(Ok(Located::OnBoundary))
            } else {
                answers.next()
            }
        });
        let at: Vec<_> = points.iter().map(|&(p, tol)| (p.into(), tol)).collect();
        // a read that fails is no evidence
        let hollow = sm::held_between_voids_only(k, &result, &at).unwrap_or_default();
        let mut doubted = None;
        for (i, (&(at, tol, of), l)) in self.points.iter().zip(located).enumerate() {
            let between_voids = match l {
                Ok(Located::InRegion {
                    material: Some(false),
                    ..
                }) => false,
                Ok(Located::OnBoundary) if hollow.get(i) == Some(&true) => true,
                _ => continue,
            };
            if self.on_another(k, at, tol, of) {
                continue;
            }
            if between_voids || !Self::in_doubt(k, &result, at, tol) {
                return Ok(Done::Refused(Error::UnionLostMaterial { at }));
            }
            doubted = doubted.or(Some(at));
        }
        Ok(match doubted {
            Some(at) if !self.holds_all(k, &result)? => {
                Done::Refused(Error::UnionLostMaterial { at })
            }
            _ => Done::Body(result, outward),
        })
    }
}

/// A point's coordinates as a key that only the very same point has.
fn place(p: [f64; 3]) -> [u64; 3] {
    p.map(f64::to_bits)
}

/// Where `b` has its vertices ([`place`]).
fn vertex_places(b: &Brep) -> KernelResult<std::collections::HashSet<[u64; 3]>> {
    b.vertex_list()
        .iter()
        .map(|&v| {
            let p = b.vertex(v)?.point;
            Ok(place([p.x, p.y, p.z]))
        })
        .collect()
}

/// The points of `b`'s boundary that [`Held`] and [`Witnesses`] look for, each with its zone
/// tolerance: its vertices, and the middle of each closed edge. A cylinder has only its seam's two
/// vertices, and where those lie on the other operand nothing else would tell that the cylinder
/// was lost (#37969).
fn held_points(k: &Kernel, b: &Brep) -> KernelResult<Vec<([f64; 3], f64)>> {
    let body_tol = brep_zone_tol_3d(k, b, SmallTopoType::NormalSize);
    let mut points = vertices(k, b)?;
    for (point, &v) in points.iter_mut().zip(b.vertex_list()) {
        match boundary_reach_of_vertex(k, b, v, body_tol) {
            Ok(reach) => point.1 = point.1.max(reach),
            Err(stop) if stop.is_cancelled() => return Err(stop),
            // an edge's end that does not evaluate says nothing about the point
            Err(_) => {}
        }
    }
    for &e in b.edge_list() {
        let rec = b.edge(e)?;
        let p = match edge::closed_edge_middle(k, b, e) {
            Ok(Some(p)) => p,
            Err(stop) if stop.is_cancelled() => return Err(stop),
            // an edge without a middle to read gives no point
            Ok(None) | Err(_) => continue,
        };
        let tol = if rec.tolerance.is_finite() && rec.tolerance > 0.0 {
            zone_tol3d(k, rec.tolerance)
        } else {
            body_tol
        };
        points.push(([p.x, p.y, p.z], tol.max(body_tol)));
    }
    Ok(points)
}

fn vertices(k: &Kernel, b: &Brep) -> KernelResult<Vec<([f64; 3], f64)>> {
    let body_tol = brep_zone_tol_3d(k, b, SmallTopoType::NormalSize);
    b.vertex_list()
        .iter()
        .map(|&v| {
            b.vertex(v).map(|v| {
                let tol = if v.tolerance.is_finite() && v.tolerance > 0.0 {
                    zone_tol3d(k, v.tolerance)
                } else {
                    body_tol
                };
                ([v.point.x, v.point.y, v.point.z], tol.max(body_tol))
            })
        })
        .collect()
}

/// The union of `bodies` under [`Contract::Closed`], with solids touching along edges or at
/// vertices allowed. Certified-disjoint components and hub-and-spoke spoke groups are merged side
/// by side in linear time ([`sm::combine_disjoint_breps`]) without intersection work, while
/// overlapping components pair spatially in 3D Morton order ([`sm::union_all_breps`]): a plate and
/// 25 pegs that each stand in it but meet no other peg batch all 25 pegs side by side first and
/// take a single boolean against the plate instead of 5 (#21438). Each union result gets
/// [`after_boolean`]'s tolerance update, as [`boolean`] does, so a later level unions a
/// repaired operand and the result passes the same check a chain of single unions does. Where
/// a pair took a boolean, the solid result also takes the validity check (pointers and
/// `AssertValid`, no volume), beyond the topology tests of [`Contract::Closed`]: a boolean can
/// build a curve the check refuses (#26689), and the list refuses that result rather than
/// return it. A single body makes no union and is untouched.
///
/// # Errors
/// [`Error::Argument`] for no body; [`Error::Empty`] for an empty result; [`Error::NotSolid`];
/// [`Error::NotSolidBecause`] for a result of a pairwise boolean the validity check refuses;
/// the kernel's error.
pub fn union_all(bodies: Vec<Body>) -> Result<Body> {
    union_all_with(bodies, Contract::Closed)
}

/// Fit every tool outside all supports before uniting the survivors. The difference
/// distributes over the union, but only in this order can we name a tool that would
/// disappear entirely. A single tool keeps its own history without an extra union.
/// No tools give `None`.
/// The routed operations carry the caller's body handles and history through each step.
///
/// # Errors
/// The first failed operation, or `consumed` with the zero-based tool index and the
/// support whose subtraction left it empty.
pub fn trim_and_union<T, S, E>(
    mut tools: Vec<T>,
    supports: &[S],
    mut cut: impl FnMut(&T, &S) -> std::result::Result<Option<T>, E>,
    consumed: impl FnOnce(usize, &S) -> E,
    unite: impl FnOnce(&[&T]) -> std::result::Result<T, E>,
) -> std::result::Result<Option<T>, E> {
    for (index, tool) in tools.iter_mut().enumerate() {
        for support in supports {
            let Some(remainder) = cut(tool, support)? else {
                return Err(consumed(index, support));
            };
            *tool = remainder;
        }
    }
    if tools.len() < 2 {
        return Ok(tools.pop());
    }
    unite(&tools.iter().collect::<Vec<_>>()).map(Some)
}

/// Whether the kernel's certified cusp heal ([`kernel_heal_curve_cusps`]) changed `b`: it trims,
/// splits or refits B-spline edge curves and UV trims that fail `SmBSplineCurve` tests 13 and
/// 14, within the tolerances `b` already has and raising none.
///
/// # Errors
/// Cancellation; a failed heal is no change.
fn cusps_healed(k: &mut Kernel, b: &mut Brep) -> KernelResult<bool> {
    match solidcore::topology::brep::p3::edit_brep(k, b, |k, b, scope| {
        kernel_heal_curve_cusps(k, b, scope.env)
    }) {
        Ok(h) => Ok(h.any_changed()),
        Err(e) if e.is_cancelled() => Err(e),
        Err(_) => Ok(false),
    }
}

/// [`union_all`] under `contract`. Each pairwise result gets [`after_boolean`]'s update as
/// it is made, so a later level unions repaired operands; the last gets
/// [`CarriedEdges::allow_in`] where a pair took a boolean.
///
/// # Errors
/// As [`union_all`]; under [`Contract::Proved`], [`Error::NotSolidBecause`] too for a result of
/// proved solids that is not proved valid and facing out.
// The operands are consumed: their bodies are taken out under the kernel's lock.
#[allow(clippy::needless_pass_by_value)]
pub fn union_all_with(bodies: Vec<Body>, contract: Contract) -> Result<Body> {
    if bodies.is_empty() {
        return Err(Error::Argument);
    }
    usable("union_all", &bodies)?;
    let balls = crate::session::ball_reading();
    let d = run_taking("union_all", &operands(&bodies), |k| {
        let mut held: Vec<(Brep, Proof)> = bodies.iter().map(take).collect();
        let expect = expect_of(k, &mut held, contract)?;
        let mut breps: Vec<Brep> = held.into_iter().map(|(b, _)| b).collect();
        if balls != BallReading::USUAL {
            for b in &mut breps {
                read_balls(b, balls)?;
            }
        }
        let done = past_glue_corners(k, breps, |k, breps| {
            let kept = Held::of(k, &breps.iter().collect::<Vec<_>>(), expect)?;
            let carried = CarriedEdges::of(&breps)?;
            let booleans = AtomicBool::new(false);
            let united = sm::union_all_breps_with(k, breps, |kernel, pairs| {
                crate::session::run_parallel(kernel, pairs, |wk, (a, b)| {
                    union_step(wk, a, b, &booleans)
                })
            });
            match united {
                Err(e) => match misplaced_as_refusal(Err(e))? {
                    done @ Done::Refused(_) => one_at_a_time(k, done, &kept, expect),
                    done => Ok(done),
                },
                Ok(Some(mut r)) => {
                    if booleans.load(Ordering::Relaxed) {
                        carried.allow_in(k, &mut r)?;
                    }
                    // a pairwise boolean can build geometry the check refuses (#26689), which the
                    // topology tests of `Contract::Closed` let through
                    if contract == Contract::Closed
                        && expect.solid()
                        && booleans.load(Ordering::Relaxed)
                    {
                        if let Some(test) = validity_failure(k, &mut r)? {
                            // a pairwise union's intersection curve can leave a tangent contact
                            // with a hook inside its tolerance (`SmBSplineCurve` test 14, #34109):
                            // the certified cusp heal refits such a curve within half its edge's
                            // tolerance, raising none, and the result is kept only if it then passes
                            if !cusps_healed(k, &mut r)? || validity_failure(k, &mut r)?.is_some() {
                                return Ok(Done::Refused(Error::NotSolidBecause(test, None)));
                            }
                        }
                    }
                    let done = finished(k, r, expect, contract)?;
                    let done = kept.refute(k, done)?;
                    if lost_material(&done) {
                        one_at_a_time(k, done, &kept, expect)
                    } else {
                        Ok(done)
                    }
                }
                Ok(None) => Ok(Done::Empty),
            }
        })?;
        if balls != BallReading::USUAL {
            return balls_put_back(done);
        }
        Ok(done)
    })?;
    result(d, Err(Error::Empty))?.ok_or(Error::Empty)
}

/// One pairwise union step for [`union_all_with`]: bodies proved apart unite side by side, while
/// any other pair is the union [`boolean`] takes (`boolean_union_constrained`: a face copied from
/// `b` prefers a region of `a` that all its mated edges border), so a list unites a pair as
/// [`boolean`] does, and `booleans` is set. Either result gets [`after_boolean`]'s update, so
/// both routes leave the same tolerances for the next level.
fn union_step(
    k: &mut Kernel,
    mut a: Brep,
    mut b: Brep,
    booleans: &AtomicBool,
) -> KernelResult<Brep> {
    sized_tolerances(k, &mut a, &mut b)?;
    let came = matched_tolerances(k, &mut a, &mut b)?;
    let coarser = CoarserTolerance::of([&a, &b]).back_to(came);
    let mut r = match union_if_apart(k, a, b)? {
        Apart::United(r) => *r,
        Apart::NotProved(a, b) => {
            booleans.store(true, Ordering::Relaxed);
            sm::boolean_union_constrained(k, *a, *b)?
        }
    };
    after_boolean(k, &mut r, coarser)?;
    Ok(r)
}

/// The input's region boxes and contact verdicts, including unresolved relationships.
#[derive(Debug)]
struct MaterialInput {
    bounds: Vec<Option<solidcore::geom::extent3d::Extent3d>>,
    contacts: BTreeMap<(usize, usize), solidcore::geom::certified::Verdict>,
}

/// A source material region, carried by its surviving faces through sessions and copies.
#[derive(Debug, Clone)]
struct MaterialOrigin {
    index: usize,
    input: Arc<MaterialInput>,
}

impl PartialEq for MaterialOrigin {
    fn eq(&self, other: &Self) -> bool {
        self.index == other.index && Arc::ptr_eq(&self.input, &other.input)
    }
}

impl solidcore::geom::attribute::AttributeHandlers for MaterialOrigin {}

const MATERIAL_ORIGIN_ID: u64 = solidcore::geom::attribute::ids::USER_1 - 14;

/// A material piece's whole boundary, including cavity shells, and its certified enclosure.
struct MaterialPiece {
    faces: Vec<FaceId>,
    bounds: Option<solidcore::geom::extent3d::Extent3d>,
}

fn material_regions(k: &Kernel, b: &Brep) -> KernelResult<Vec<MaterialPiece>> {
    let mut regions = Vec::new();
    for (id, region) in b.regions().iter().filter(|(_, r)| r.is_void() == 0) {
        let mut faces = BTreeSet::new();
        for shell in region.get_shells(None, |_, _| Ok(false))? {
            for fu in b.shell(shell)?.get_faceuses()? {
                if let Some(face) = b.faceuse(fu)?.face {
                    faces.insert(face);
                }
            }
        }
        regions.push(MaterialPiece {
            faces: faces.into_iter().collect(),
            bounds: solidcore::boolean::apart::certified_region_box(k, b, id)?,
        });
    }
    Ok(regions)
}

/// Whether this blend began with separate material pieces. A one-piece input must not
/// enter the repair even if the construction temporarily creates more regions.
pub(crate) fn has_material_contacts(b: &Brep) -> bool {
    b.face_list().iter().any(|&f| {
        b.entity_attributes(EntityRef::Face(f))
            .into_iter()
            .any(|(_, a)| a.attribute_id() == MATERIAL_ORIGIN_ID)
    })
}

/// Boundaries of the original pieces after blending, before using result region nesting.
/// A swallowed loose shell can already be filed inside the filled piece's region. Taking
/// that region's shells would then copy the ball into both operands, or read it as a cavity.
/// Edges connect the new blend faces to their supports; common input provenance also keeps
/// a piece's cavity walls with its outside. An edge shared only by old faces does not weld
/// their input pieces. The exact contact query sees each whole fill.
fn blended_material_pieces(k: &Kernel, b: &Brep) -> KernelResult<Vec<MaterialPiece>> {
    let mut links: BTreeMap<FaceId, Vec<FaceId>> = BTreeMap::new();
    let mut origins: BTreeMap<usize, (MaterialOrigin, FaceId)> = BTreeMap::new();
    let mut sourced = BTreeSet::new();
    for &face in b.face_list() {
        k.check_cancelled("blend::material_boundaries")?;
        for (_, attr) in b.entity_attributes(EntityRef::Face(face)) {
            if attr.attribute_id() != MATERIAL_ORIGIN_ID {
                continue;
            }
            let Some(origin) = attr.application_value::<MaterialOrigin>() else {
                continue;
            };
            sourced.insert(face);
            match origins.get(&origin.index) {
                Some((first, other)) if Arc::ptr_eq(&first.input, &origin.input) => {
                    links.entry(face).or_default().push(*other);
                    links.entry(*other).or_default().push(face);
                }
                Some(_) => {}
                None => {
                    origins.insert(origin.index, (origin.clone(), face));
                }
            }
        }
    }
    for &edge in b.edge_list() {
        k.check_cancelled("blend::material_boundaries")?;
        let faces = edge::faces(b, edge, None)?;
        if let Some(&fresh) = faces.iter().find(|f| !sourced.contains(*f)) {
            for &face in &faces {
                if face != fresh {
                    links.entry(fresh).or_default().push(face);
                    links.entry(face).or_default().push(fresh);
                }
            }
        }
    }
    let mut seen = BTreeSet::new();
    let mut regions = Vec::new();
    for &root in b.face_list() {
        if seen.contains(&root) {
            continue;
        }
        let mut todo = vec![root];
        let mut faces = BTreeSet::new();
        while let Some(face) = todo.pop() {
            k.check_cancelled("blend::material_boundaries")?;
            if !seen.insert(face) {
                continue;
            }
            faces.insert(face);
            todo.extend(links.get(&face).into_iter().flatten().copied());
        }
        let faces: Vec<_> = faces.into_iter().collect();
        regions.push(MaterialPiece {
            bounds: solidcore::boolean::apart::certified_faces_box(k, b, &faces)?,
            faces,
        });
    }
    Ok(regions)
}

/// Copy only a piece's boundary, with the existing attribute-carrying face copy. No copy
/// of the other pieces is made. Alternating flags retain the enclosed voids as voids.
/// A cut may have divided an original piece into several closed material regions.
fn material_region_copy(
    k: &mut Kernel,
    b: &mut Brep,
    region: &MaterialPiece,
) -> KernelResult<Brep> {
    use solidcore::geom::tol::USE_DEFAULT;
    use solidcore::topology::brep::p3::new_brep;
    use solidcore::topology::brep::p7::copy_faces_carrying_checked;

    let mut part = new_brep(k, USE_DEFAULT, USE_DEFAULT)?;
    // The destination is empty: retain even a source tolerance below the context default.
    // CopyFaces only grows tolerances and must not widen this region's on construction.
    part.set_tolerance(b.tolerance());
    copy_faces_carrying_checked(k, b, &region.faces, &mut part, |_, cause| cause)?;
    solidcore::topology::brep::p5::set_alternating_void_flags(&mut part)?;
    if !part.regions().iter().any(|(_, r)| r.is_void() == 0) || !is_manifold_solid(&part)? {
        return Err(SolidError::invalid_input(
            "blend::material_region_copy",
            "the selected boundary does not enclose closed material",
        ));
    }
    Ok(part)
}

/// Each region needed for a contact query is copied once, not once per pair. The query is
/// read-only except for the kernel's cached trims. An undecided query proves neither
/// contact nor separation; the result finalizer may try the exact union without making
/// its failure a reason to refuse the blend.
fn material_contact(
    k: &mut Kernel,
    b: &mut Brep,
    regions: &[MaterialPiece],
    cache: &mut BTreeMap<usize, Brep>,
    pair: (usize, usize),
) -> KernelResult<solidcore::geom::certified::Verdict> {
    use solidcore::geom::certified::Verdict;
    let (i, j) = pair;
    for index in [i, j] {
        if let std::collections::btree_map::Entry::Vacant(slot) = cache.entry(index) {
            let region = regions.get(index).ok_or_else(|| {
                SolidError::invalid_input("blend::material_contact", "missing material region")
            })?;
            slot.insert(material_region_copy(k, b, region)?);
        }
    }
    let mut a = cache.remove(&i).ok_or_else(|| {
        SolidError::invalid_input("blend::material_contact", "missing copied material region")
    })?;
    let contact = match cache.get_mut(&j) {
        Some(other) => {
            let tol = brep_zone_tol_3d(k, b, SmallTopoType::NormalSize);
            solidcore::query::contact::meets(k, &mut a, other, tol).map(|c| c.verdict)
        }
        None => Ok(Verdict::Undecided),
    };
    cache.insert(i, a);
    match contact {
        Err(e) if e.is_cancelled() => Err(e),
        // A failed optional query is no separation proof. The copies are ready for Join.
        Err(_) => Ok(Verdict::Undecided),
        Ok(verdict) => {
            #[cfg(test)]
            if MATERIAL_UNION_TEST.with(std::cell::Cell::get) == Some(MaterialUnionTest::Unproved) {
                return Ok(Verdict::Undecided);
            }
            Ok(verdict)
        }
    }
}

/// Remember the input's contacts for a helper without an edge selection. Most blends call
/// [`remember_material_contacts_at`] at their picked edges first, so this is then a no-op.
pub(crate) fn remember_material_contacts(k: &mut Kernel, b: &mut Brep) -> KernelResult<()> {
    if b.regions().iter().filter(|(_, r)| r.is_void() == 0).count() < 2 {
        return Ok(());
    }
    let faces = b.face_list().to_vec();
    remember_material_contacts_at(k, b, &faces)
}

/// Remember the input's contacts beside the selected faces, before geometry changes.
/// Certified-disjoint regions need no copies or exact queries. Unselected box-overlapping
/// pairs stay unresolved; only a proved input contact may suppress a later union request.
/// Nested passes keep the outer input's marks.
pub(crate) fn remember_material_contacts_at(
    k: &mut Kernel,
    b: &mut Brep,
    selected: &[FaceId],
) -> KernelResult<()> {
    use solidcore::boolean::apart::boxes_meet;
    use solidcore::geom::attribute::{Attribute, Behavior};
    use solidcore::geom::certified::Verdict;

    if b.regions().iter().filter(|(_, r)| r.is_void() == 0).count() < 2
        || b.face_list().iter().any(|&f| {
            b.entity_attributes(EntityRef::Face(f))
                .into_iter()
                .any(|(_, a)| a.attribute_id() == MATERIAL_ORIGIN_ID)
        })
    {
        return Ok(());
    }
    let regions = match material_regions(k, b) {
        Ok(regions) => regions,
        Err(e) if e.is_cancelled() => return Err(e),
        // A failed selection/provenance read is no reason to refuse a blend that builds.
        Err(_) => return Ok(()),
    };
    let selected: BTreeSet<_> = selected.iter().copied().collect();
    let mut pairs = BTreeSet::new();
    for (i, a) in regions
        .iter()
        .enumerate()
        .filter(|(_, r)| r.faces.iter().any(|f| selected.contains(f)))
    {
        for (j, other) in regions.iter().enumerate() {
            k.check_cancelled("blend::remember_material_contacts")?;
            if i != j && boxes_meet(a.bounds.as_ref(), other.bounds.as_ref()) {
                pairs.insert((i.min(j), i.max(j)));
            }
        }
    }
    let mut cache = BTreeMap::new();
    let mut contacts = BTreeMap::new();
    for pair in pairs {
        let contact = match material_contact(k, b, &regions, &mut cache, pair) {
            Ok(verdict) => verdict,
            Err(e) if e.is_cancelled() => return Err(e),
            Err(_) => Verdict::Undecided,
        };
        contacts.insert(pair, contact);
    }
    let input = Arc::new(MaterialInput {
        bounds: regions.iter().map(|r| r.bounds).collect(),
        contacts,
    });
    for (index, region) in regions.iter().enumerate() {
        for &face in &region.faces {
            b.add_attribute(
                EntityRef::Face(face),
                Attribute::application(
                    MATERIAL_ORIGIN_ID,
                    Behavior::Copy,
                    MaterialOrigin {
                        index,
                        input: Arc::clone(&input),
                    },
                ),
            )?;
        }
    }
    Ok(())
}

/// The input relationship that controls a result pair's treatment.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MaterialRelationship {
    /// All source pairs were proved separate.
    Apart,
    /// At least one source pair already met: preserve that input decomposition.
    ExistingContact,
    /// Missing provenance or an undecided input query is no separation certificate.
    /// Check the result and try Join; a failed attempt cannot prove overlap.
    UnresolvedInput,
}

/// Classify all source pairs. A known input contact takes precedence; otherwise any
/// unresolved source pair keeps the relationship explicitly unresolved.
fn material_relationship(
    b: &Brep,
    a: &MaterialPiece,
    other: &MaterialPiece,
) -> MaterialRelationship {
    use solidcore::geom::certified::Verdict;

    let origins = |r: &MaterialPiece| {
        r.faces
            .iter()
            .flat_map(|&f| {
                b.entity_attributes(EntityRef::Face(f))
                    .into_iter()
                    .filter(|(_, attr)| attr.attribute_id() == MATERIAL_ORIGIN_ID)
                    .filter_map(|(_, attr)| attr.application_value::<MaterialOrigin>())
            })
            .collect::<Vec<_>>()
    };
    let (ours, theirs) = (origins(a), origins(other));
    let mut relationship = if ours.is_empty() || theirs.is_empty() {
        MaterialRelationship::UnresolvedInput
    } else {
        MaterialRelationship::Apart
    };
    for a in &ours {
        for b in &theirs {
            if !Arc::ptr_eq(&a.input, &b.input) {
                relationship = MaterialRelationship::UnresolvedInput;
                continue;
            }
            if a.index == b.index {
                return MaterialRelationship::ExistingContact;
            }
            let pair = (a.index.min(b.index), a.index.max(b.index));
            if !solidcore::boolean::apart::boxes_meet(
                a.input.bounds.get(a.index).and_then(Option::as_ref),
                a.input.bounds.get(b.index).and_then(Option::as_ref),
            ) {
                continue;
            }
            match a.input.contacts.get(&pair) {
                Some(Verdict::Yes) => return MaterialRelationship::ExistingContact,
                Some(Verdict::No) => {}
                Some(Verdict::Undecided) | None => {
                    relationship = MaterialRelationship::UnresolvedInput;
                }
            }
        }
    }
    relationship
}

/// Remove the temporary input provenance before returning the blend to its caller.
pub(crate) fn forget_material_contacts(b: &mut Brep) -> KernelResult<()> {
    let mut marks = Vec::new();
    for &face in b.face_list() {
        for (handle, attr) in b.entity_attributes(EntityRef::Face(face)) {
            if attr.attribute_id() == MATERIAL_ORIGIN_ID {
                marks.push((face, handle));
            }
        }
    }
    for (face, handle) in marks {
        b.remove_attribute(EntityRef::Face(face), handle)?;
    }
    Ok(())
}

/// Unite only material regions newly reached by faces this blend made. First select candidate
/// pairs on the body itself using certified boundary boxes; no candidate means no copy/union.
/// Known input contacts keep their decomposition; unresolved input relationships must
/// be checked in the result. An exact result separation proof needs no union.
/// An undecided contact goes through Join's exact union, which also handles containment
/// and crossings missed by the contact query's bounded witness search. Only proved contacts
/// make a failed union a refusal; an unproved pair whose copy or union fails stays as given.
/// Proved pairs unite first, so an optional union cannot prevent their repair.
/// The other regions keep their topology and attributes, outside the union.
///
/// # Errors
/// Cancellation; a proved contact's union error, or failure to reinsert its result.
pub(crate) fn unite_material_regions(
    k: &mut Kernel,
    b: &mut Brep,
    changed: &[FaceId],
) -> KernelResult<bool> {
    use solidcore::boolean::apart::boxes_meet;
    use solidcore::geom::certified::Verdict;

    if changed.is_empty() || !has_material_contacts(b) {
        return Ok(false);
    }
    let regions = match blended_material_pieces(k, b) {
        Ok(regions) => regions,
        Err(e) if e.is_cancelled() => return Err(e),
        // No exact contact has been established, so this cannot introduce a new refusal.
        Err(_) => return Ok(false),
    };
    let changed: BTreeSet<_> = changed.iter().copied().collect();
    let mut candidates = BTreeSet::new();
    // Only changed regions seed the search. With one fillet this compares n boxes, rather
    // than walking every pair of the n untouched pieces and then discarding those pairs.
    for (i, a) in regions
        .iter()
        .enumerate()
        .filter(|(_, r)| r.faces.iter().any(|f| changed.contains(f)))
    {
        for (j, other) in regions.iter().enumerate() {
            if i == j || !boxes_meet(a.bounds.as_ref(), other.bounds.as_ref()) {
                continue;
            }
            match material_relationship(b, a, other) {
                MaterialRelationship::ExistingContact => {}
                MaterialRelationship::Apart | MaterialRelationship::UnresolvedInput => {
                    candidates.insert((i.min(j), i.max(j)));
                }
            }
        }
    }
    let mut cache = BTreeMap::new();
    let mut contacts = BTreeMap::new();
    for pair in candidates {
        k.check_cancelled("blend::unite_material_regions")?;
        match material_contact(k, b, &regions, &mut cache, pair) {
            Ok(Verdict::No) => {}
            Ok(contact) => {
                contacts.insert(pair, contact);
            }
            Err(e) if e.is_cancelled() => return Err(e),
            // No contact was proved, including when a piece cannot be copied as closed
            // material. Its original boundary must stay in the blend unchanged.
            Err(_) => {}
        }
    }
    if contacts.is_empty() {
        return Ok(false);
    }
    let mut owners: BTreeMap<_, _> = regions.iter().enumerate().map(|(i, _)| (i, i)).collect();
    let mut reached = BTreeSet::new();
    let mut proved = false;
    for certainty in [Verdict::Yes, Verdict::Undecided] {
        for (&(left, right), &contact) in &contacts {
            if contact != certainty {
                continue;
            }
            k.check_cancelled("blend::unite_material_regions")?;
            let i = owners.get(&left).copied().unwrap_or(left);
            let j = owners.get(&right).copied().unwrap_or(right);
            if i == j {
                continue;
            }
            let united = match (cache.get(&i), cache.get(&j)) {
                (Some(a), Some(b)) => material_union(k, a, b),
                _ => Err(SolidError::invalid_input(
                    "blend::unite_material_regions",
                    "a union candidate has no material region",
                )),
            };
            let united = match united {
                Ok(united) => united,
                Err(e) if e.is_cancelled() || contact == Verdict::Yes => return Err(e),
                Err(_) => continue,
            };
            proved |= contact == Verdict::Yes;
            cache.insert(i, united);
            cache.remove(&j);
            for (index, owner) in &mut owners {
                if *owner == i || *owner == j {
                    reached.insert(*index);
                    *owner = i;
                }
            }
        }
    }
    if reached.is_empty() {
        return Ok(false);
    }
    let removed: Vec<_> = regions
        .iter()
        .enumerate()
        .filter(|(i, _)| reached.contains(i))
        .flat_map(|(_, r)| r.faces.iter().copied())
        .collect();
    let roots: BTreeSet<_> = reached
        .iter()
        .filter_map(|i| owners.get(i).copied())
        .collect();
    let assembled: KernelResult<Brep> = (|| {
        // Reinsertion can fail after deleting faces. Commit it only as a whole, with the
        // same ids, attributes and definitions on every untouched piece.
        let mut result = b.clone_for_trial_keeping_definitions()?;
        let mut groups = roots.into_iter().filter_map(|i| cache.remove(&i));
        if reached.len() == regions.len() {
            if let Some(first) = groups.next() {
                result = first;
            }
        } else {
            touching::without(k, &mut result, &removed, None)?;
        }
        // As gather does, insert topology without globally relabelling nesting.
        for mut group in groups {
            use solidcore::topology::brep::p3::{
                merge_brep, notify_serial, topology_ref, with_kernel_callbacks,
            };
            if group.tolerance() < result.tolerance() {
                result.set_tolerance(group.tolerance());
            }
            let serial = notify_serial(&mut k.context, &mut group)?;
            let source_key = move |e| topology_ref(serial, e);
            with_kernel_callbacks(k, &mut result, |k, target, env| {
                merge_brep(k, env, target, &group, &source_key, None, None, false)
            })?;
        }
        result.refresh_cached_topology();
        Ok(result)
    })();
    match assembled {
        Ok(result) => {
            *b = result;
            Ok(true)
        }
        Err(e) if e.is_cancelled() || proved => Err(e),
        Err(_) => Ok(false),
    }
}

/// One candidate union on copies: failure never consumes a previously united group.
fn material_union(k: &mut Kernel, a: &Brep, b: &Brep) -> KernelResult<Brep> {
    let a = brep_copy(k, a)?;
    let b = brep_copy(k, b)?;
    #[cfg(test)]
    if MATERIAL_UNION_TEST.with(std::cell::Cell::take).is_some() {
        // Simulate an attempt that changed an operand before failing. Neither the saved
        // group nor the blend may receive these partial edits.
        let mut a = a;
        let face = a.face_list().first().copied();
        if let Some(face) = face {
            a.face_mut(face)?.surface = None;
        }
        return Err(SolidError::invalid_input(
            "blend::material_union",
            "the test's candidate union failed",
        ));
    }
    union_step(k, a, b, &AtomicBool::new(false))
}

/// The unit-test failure seam used for blend construction steps: fail one candidate union
/// with either its measured contact or an unresolved query. Never compiled into the library.
#[cfg(test)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MaterialUnionTest {
    Unproved,
    Proved,
}

#[cfg(test)]
thread_local! {
    pub(crate) static MATERIAL_UNION_TEST: std::cell::Cell<Option<MaterialUnionTest>> =
        const { std::cell::Cell::new(None) };
}

/// `a` op `b` for sheets of planar faces on one plane (`SmApiBoolean2d`): `None` when either has
/// no face (where the kernel succeeds without a result) or the result is empty.
///
/// Not upstream (#27249): an operand whose faces touch with their boundaries apart
/// ([`sm::faces_that_meet`]) has each group of such faces united first ([`united_faces`]). The
/// kernel's 2D boolean relates the entities of the two operands, never those of one operand to
/// each other. A sheet of one planar face per closed outline (the copper of `PCBCraft`, made
/// with `make_face_with_curves`) gives each face its own boundary, so where two faces touch
/// at a point each keeps its own vertex there, or the touch lies inside an edge of each. A cut
/// by such a sheet related the vertex the boolean made at the touch to one face's entity and
/// was then asked for the other's ("another entity is already related to the other one",
/// refused), or classified the pieces around the touch wrongly: the cut came out empty, and
/// an intersection came out as the whole of the other operand. United, the faces share one
/// vertex at each touch, as faces that met in an earlier boolean do. As a set, an operand is
/// the union of its faces whatever its topology, so the union answers the same question; the
/// operand's faces can be fewer where touching faces were merged. An operand with no such
/// touch is used as given, with no extra work but the test ([`sm::faces_that_meet`], which
/// compares every two faces' boxes). An operand whose touching faces cannot be united is
/// refused, not used as given, as the boolean would then give the wrong result this union is
/// for.
///
/// # Errors
/// The kernel's error; those of the face test; [`Error::Refused`] (`boolean2d`, naming the
/// union of touching faces) when such a union is refused or comes out empty, the kernel's
/// words in the thread's failure detail. A cancellation, work out of fuel or a panic is
/// returned as it is.
pub fn boolean2d(a: Body, b: Body, op: BooleanOp) -> Result<Option<Body>> {
    let a = as_one_where_touching(a)?;
    let b = as_one_where_touching(b)?;
    boolean2d_as_given(a, b, op)
}

/// `x` with its touching faces united ([`united_faces`]), or `x` as given when none touch.
///
/// # Errors
/// [`boolean2d`]'s.
fn as_one_where_touching(x: Body) -> Result<Body> {
    let several = x.counts().is_ok_and(|c| c[0] > 1);
    if !several {
        return Ok(x);
    }
    Ok(united_faces(&x)?.unwrap_or(x))
}

/// Not upstream (#27249): `b` with each group of its faces that touch with their boundaries
/// apart ([`sm::faces_that_meet`]; faces that touch through others are one group) replaced by
/// their union (`SmApiBoolean2d`'s union of each face's own sheet in turn), the faces in no
/// group of two or more kept as they are; `None` when no two faces of `b` touch so. `b` is
/// unchanged. Each united face is a copy of `b` with every other face taken out, and each
/// group is folded one face at a time, then into the faces that touch nothing: the work grows
/// with the faces of `b` times those that touch, and with the number of groups times the
/// size of `b`.
///
/// # Errors
/// Those of the face test; [`Error::Refused`] when a copy or a union is refused or a union
/// comes out empty (a cancellation, work out of fuel or a panic as it is).
fn united_faces(b: &Body) -> Result<Option<Body>> {
    let order = b.own_order();
    let n = order.faces.len();
    if n < 2 {
        return Ok(None);
    }
    let groups = run_on("boolean2d_meeting_faces", &[("brep", b)], |k| {
        let g = b.lock();
        // `Some` only to make the answer one a session call can return
        sm::faces_that_meet(k, &g, &order.faces).map(Some)
    })?
    .ok_or(Error::Empty)?;
    if groups.iter().all(|group| group.len() < 2) {
        return Ok(None);
    }
    united_groups(b, &order, &groups)
        .map(Some)
        .map_err(|e| match e {
            Error::Cancelled | Error::OutOfFuel { .. } | Error::Internal(_) => e,
            _ => Error::Refused {
                operation: "boolean2d",
                reason: "an operand's faces that touch with their boundaries apart could not be \
                         united first",
            },
        })
}

/// [`united_faces`]'s union: the faces of `b` in no group of two or more as they are, then
/// each such group's faces united one by one, each from a copy of `b` with every other face
/// taken out ([`crate::trim::remove_faces`]).
///
/// # Errors
/// Those of the copies and of the unions; [`Error::Empty`] for a union that came out empty.
fn united_groups(b: &Body, order: &Order, groups: &[Vec<usize>]) -> Result<Body> {
    let n = order.faces.len();
    // `b` with only the record faces `keep`
    let only = |keep: &[usize]| -> Result<Body> {
        let mut kept = vec![false; n];
        for &i in keep {
            if let Some(slot) = kept.get_mut(i) {
                *slot = true;
            }
        }
        let others: Vec<usize> = (0..n)
            .filter(|&i| !kept.get(i).copied().unwrap_or(false))
            .collect();
        crate::trim::remove_faces(b, order, &others)
    };
    let union = |x: Body, y: Body| -> Result<Body> {
        boolean2d_as_given(x, y, BooleanOp::Union)?.ok_or(Error::Empty)
    };
    let alone: Vec<usize> = groups
        .iter()
        .filter(|group| group.len() < 2)
        .flatten()
        .copied()
        .collect();
    let mut acc = if alone.is_empty() {
        None
    } else {
        Some(only(&alone)?)
    };
    for group in groups.iter().filter(|group| group.len() > 1) {
        let mut united: Option<Body> = None;
        for &i in group {
            let face = only(&[i])?;
            united = Some(match united {
                None => face,
                Some(prev) => union(prev, face)?,
            });
        }
        if let Some(united) = united {
            acc = Some(match acc {
                None => united,
                Some(prev) => union(prev, united)?,
            });
        }
    }
    acc.ok_or(Error::Empty)
}

/// [`boolean2d`] of `b` as given, its faces not united first.
///
/// # Errors
/// The kernel's error.
fn boolean2d_as_given(a: Body, b: Body, op: BooleanOp) -> Result<Option<Body>> {
    let both = [a, b];
    usable("SmApiBoolean2d", &both)?;
    let d = run_taking("SmApiBoolean2d", &operands(&both), |k| {
        let [a, b] = &both;
        let ((ca, _), (cb, _)) = (take(a), take(b));
        if ca.face_list().is_empty() || cb.face_list().is_empty() {
            return Ok(Done::Empty);
        }
        let kind = match op {
            BooleanOp::Union => Boolean2d::Union,
            BooleanOp::Subtract => Boolean2d::Difference,
            BooleanOp::Intersect => Boolean2d::Intersection,
        };
        match sm::boolean_2d(k, ca, cb, kind)? {
            Boolean2dOutcome::Result(r) => finished(k, r, Expect::FACES, Contract::Closed),
            Boolean2dOutcome::Unassigned { .. } => Ok(Done::Empty),
        }
    })?;
    result(d, Ok(None))
}

/// Not upstream (#37969): whether `a` and `b` hold the same volume ([`same_volume`]). `true`
/// where that cannot be told.
///
/// # Errors
/// A cancellation.
fn hold_the_same(k: &Kernel, a: &Brep, b: &Brep) -> KernelResult<bool> {
    #[cfg(test)]
    tests::asked(1);
    let of = |b: &Brep| {
        let volume = b
            .clone_for_trial_keeping_definitions()
            .and_then(|mut b| brep_volume_default(k, &mut b, 1e-6));
        match volume {
            Err(stop) if stop.is_cancelled() => Err(stop),
            volume => Ok(volume.ok()),
        }
    };
    let (Some(a), Some(b)) = (of(a)?, of(b)?) else {
        return Ok(true);
    };
    Ok(same_volume(a, b))
}

/// The topology counts an imprint can change: faces, edges, vertices.
fn counts(b: &Brep) -> [usize; 3] {
    [
        b.face_list().len(),
        b.edge_list().len(),
        b.vertex_list().len(),
    ]
}

/// `tool`'s edges imprinted on `body` (`SmApiBooleanWithOptions(SM_BO_IMPRINT)`: cookie cutter
/// off, imprinting on, post-process off, imprint-and-classify off, keep other on) under
/// [`Contract::Closed`]: the result needs only faces left, and the imprint changed `body` when
/// its face count moved (a face cut). When it changed nothing the body comes back as the
/// kernel left it, never dropped.
///
/// # Errors
/// [`Error::Empty`] for an empty result; the kernel's error.
pub fn imprint(body: Body, tool: Body) -> Result<(Body, bool)> {
    imprint_with(body, tool, Contract::Closed)
}

/// [`imprint`] under `contract`. Under [`Contract::Proved`] the result has the result contract
/// ([`finish_proved`]: a proved solid in gives a proved solid out), and the imprint changed
/// `body` when its face, edge or vertex count moved (a face cut, an edge split).
///
/// # Errors
/// As [`imprint`]; under [`Contract::Proved`], [`Error::NotSolidBecause`] when a solid body
/// comes out not proved a solid.
pub fn imprint_with(body: Body, tool: Body, contract: Contract) -> Result<(Body, bool)> {
    let (b, before, after) = imprinted(body, tool, contract)?;
    let changed = match contract {
        Contract::Closed => after[0] != before[0],
        Contract::Proved => after != before,
    };
    Ok((b, changed))
}

/// [`imprint`], the flag saying whether the imprint placed anything on `body`: its face, edge
/// or vertex count moved. Besides a face cut, that is an edge placed inside a face without
/// cutting it (an intersection curve that ends inside the face, as where a wall swept from a
/// spline meets a face wider than it) or an edge split where the tool touches it, which
/// [`imprint`]'s flag (a face cut) leaves out (solidcore#3563). For callers that want where the
/// tool meets `body`, not only whether it cut a face.
///
/// # Errors
/// As [`imprint`].
pub fn imprint_edges(body: Body, tool: Body) -> Result<(Body, bool)> {
    let (b, before, after) = imprinted(body, tool, Contract::Closed)?;
    Ok((b, after != before))
}

/// The imprint of [`imprint_with`] and `body`'s face, edge and vertex counts before and after it.
fn imprinted(body: Body, tool: Body, contract: Contract) -> Result<(Body, [usize; 3], [usize; 3])> {
    let both = [body, tool];
    usable("SmApiBooleanWithOptions", &both)?;
    let mut before = [0; 3];
    let d = run_taking("SmApiBooleanWithOptions", &operands(&both), |k| {
        let [body, tool] = &both;
        let ((mut a, proof), (mut t, _)) = (take(body), take(tool));
        before = counts(&a);
        // an imprint under the default contract needs only faces left of its result
        let expect = match contract {
            Contract::Closed => Expect::FACES,
            Contract::Proved => Expect::under(k, &mut a, proof, contract)?,
        };
        sized_tolerances(k, &mut a, &mut t)?;
        matched_tolerances(k, &mut a, &mut t)?;
        let options = MergeOptions::new(false, true, false, false, true);
        let r = sm::boolean_with_options(k, a, t, BooleanOperation::Imprint, options)?.result;
        finished(k, r, expect, contract)
    })?;
    match d {
        Done::Body(b, outward) => {
            let after = counts(&b);
            Ok((Body::held(*b, outward), before, after))
        }
        Done::Empty => Err(Error::Empty),
        Done::Refused(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex, PoisonError};

    use super::*;
    use crate::session::{self, set_failure_hook, Failure};
    use crate::{make_cylinder, CheckLevel};
    use solidcore_record::brep::Brep as Record;

    std::thread_local! {
        static ASKED: std::cell::Cell<[usize; 3]> = const { std::cell::Cell::new([0; 3]) };
    }

    /// Counts what [`Witnesses::refute_whole`] asks on this thread: 0 for an operand's points
    /// read against the other body, 1 for a pair of volumes measured, 2 for an operand's vertices
    /// looked for in the result.
    pub(super) fn asked(what: usize) {
        ASKED.with(|a| {
            let mut n = a.get();
            n[what] += 1;
            a.set(n);
        });
    }

    /// `a` and `b` intersected: the volume, and what [`asked`] counted.
    fn shared(a: Body, b: Body) -> (f64, [usize; 3]) {
        ASKED.set([0; 3]);
        let r = boolean(a, b, BooleanOp::Intersect).unwrap().unwrap();
        (r.volume(1e-8).unwrap(), ASKED.get())
    }

    fn cut(a: Body, b: Body) -> Body {
        boolean(a, b, BooleanOp::Subtract).unwrap().unwrap()
    }

    /// A 40 x 40 x 5 plate with 3 x 3 round holes of radius 2.
    fn holed_plate() -> Body {
        let mut plate = make_box([0.0; 3], [40.0, 40.0, 5.0]).unwrap();
        for (x, y) in (0..9).map(|n| (n / 3, n % 3)) {
            let at = [10.0 + 10.0 * f64::from(x), 10.0 + 10.0 * f64::from(y), -1.0];
            plate = cut(plate, make_cylinder(at, 2.0, 7.0).unwrap());
        }
        plate
    }

    /// An intersection as rich in faces as an operand that lost a vertex of it is let through
    /// with no point read against the other body and no volume measured: a plate with holes
    /// trimmed along one side, whose points are many, and a rod laid along the wall of a round
    /// body, beside which one point's ray is long. One that holds the whole operand reads its
    /// points, and measures no volume where none of them lies outside.
    #[test]
    fn an_intersection_that_lost_a_vertex_reads_no_point_and_measures_no_volume() {
        all_fixes();
        let trimmed = make_box([-5.0, -5.0, -5.0], [43.0, 50.0, 15.0]).unwrap();
        let (v, [points, volumes, looked]) = shared(holed_plate(), trimmed);
        let holes = 9.0 * std::f64::consts::PI * 4.0 * 5.0;
        assert!((v - (38.0 * 40.0 * 5.0 - holes)).abs() < 1e-6 * v, "{v}");
        assert_eq!((points, volumes), (0, 0));
        assert!(looked > 0, "the result has faces enough to be the plate");

        let round = make_cylinder([0.0; 3], 300.0, 100.0).unwrap();
        let rod = make_cylinder([-300.0, 0.0, -3.0], 10.0, 106.0).unwrap();
        let (_, [points, volumes, looked]) = shared(round, rod);
        assert_eq!((points, volumes), (0, 0));
        assert!(looked > 0, "the result has faces enough to be the rod");

        let around = make_box([-5.0; 3], [50.0, 50.0, 15.0]).unwrap();
        let (v, [points, volumes, _]) = shared(holed_plate(), around);
        assert!((v - (8000.0 - holes)).abs() < 1e-6 * v, "{v}");
        assert_eq!((points, volumes), (1, 0));
    }

    /// A vertex that the merge took away with an edge it did not need is still on the faces of a
    /// result that is the operand whole, so it does not tell that the result is not; one cut off
    /// does.
    #[test]
    fn a_vertex_merged_away_does_not_tell_that_an_operand_is_not_whole() {
        all_fixes();
        let result = make_box([0.0; 3], [10.0, 20.0, 30.0]).unwrap();
        run_on("test", &[("result", &result)], |k| {
            read_locked(&result, |b| {
                let mut all = vertices(k, b)?;
                assert!(can_be_whole(k, b, &all)?);
                let tol = all[0].1;
                let merged = [([4.0, 0.0, 0.0], tol), ([4.0, 7.0, 30.0], tol)];
                all.extend(merged);
                assert!(can_be_whole(k, b, &all)?);
                for off in [2.0 * tol, 0.01] {
                    let gone = [([4.0, 0.0, -off], tol)];
                    let whole = off < well_off_tol3d(tol);
                    assert_eq!(can_be_whole(k, b, &gone)?, whole, "{off} off");
                }
                Ok(())
            })
        })
        .unwrap();
    }

    fn all_fixes() {
        session::set_thread_fixes(solidcore::kernel::UpstreamFixes::NAMES.iter().copied()).unwrap();
    }

    #[test]
    fn trim_and_union_reports_a_tool_consumed_by_successive_cuts() {
        // A bit for each region. Only the second tool disappears, on the second cut.
        let result = trim_and_union(
            vec![0b111u8, 0b110],
            &[0b010u8, 0b100],
            |tool, support| {
                let rest = *tool & !*support;
                Ok((rest != 0).then_some(rest))
            },
            |index, support| (index, *support),
            |_| panic!("a lost tool must be reported before the union"),
        );
        assert_eq!(result, Err((1, 0b100)));
    }

    #[test]
    fn crossing_reports_the_second_operands_original_face_slots() {
        use solidcore::math::Point3;
        use solidcore::topology::FaceId;

        let [first_copy, second_copy, first_source, second_source] =
            [0, 1, 727, 350].map(FaceId::from_index);
        let at = Point3::new(1.0, 2.0, 3.0);
        let mut source = CopyBrepMap::new();
        source.set_at(EntityRef::Face(first_copy), EntityRef::Face(first_source));
        source.set_at(EntityRef::Face(second_copy), EntityRef::Face(second_source));
        let refusal = SolidError::boolean(
            "boolean::api_brep::boolean",
            BooleanFailure::OperandSelfIntersects {
                face_a: first_copy,
                face_b: second_copy,
                in_other: true,
                at,
            },
        );
        let mapped = crossing_in_source_faces(refusal, &CopyBrepMap::new(), &source);
        assert_eq!(
            mapped.boolean_failure(),
            Some(&BooleanFailure::OperandSelfIntersects {
                face_a: second_source,
                face_b: first_source,
                in_other: true,
                at,
            })
        );
    }

    #[test]
    fn sheets_with_no_face_give_no_result() {
        all_fixes();
        let a = Body::new(Brep::new());
        let b = make_box([0.0, 0.0, 0.0], [1.0, 1.0, 1.0]).unwrap();
        assert!(boolean2d(a, b, BooleanOp::Union).unwrap().is_none());
    }

    /// Two disjoint boxes intersect to no result (`Ok(None)`), not an error, with the tolerance
    /// update in place: the empty result has no vertex, so there is no gap to close, and the
    /// empty contract holds through the new call.
    #[test]
    fn disjoint_boxes_intersect_to_no_result_with_the_update_in_place() {
        all_fixes();
        let a = make_box([0.0, 0.0, 0.0], [1.0, 1.0, 1.0]).unwrap();
        let b = make_box([3.0, 0.0, 0.0], [1.0, 1.0, 1.0]).unwrap();
        assert!(boolean(a, b, BooleanOp::Intersect).unwrap().is_none());
    }

    /// Disjoint solids unioned through `union_all` with the tolerance update in place: the body
    /// holds both boxes, its volume is the closed form, and its proof stands.
    #[test]
    fn disjoint_boxes_union_all_measures_the_closed_form_with_the_update_in_place() {
        all_fixes();
        let a = make_box([0.0, 0.0, 0.0], [1.0, 1.0, 1.0]).unwrap();
        let b = make_box([3.0, 0.0, 0.0], [1.0, 1.0, 1.0]).unwrap();
        let u = union_all(vec![a, b]).unwrap();
        let v = u.volume(1e-8).unwrap();
        assert!((v - 2.0).abs() < 2.0 * 1e-9, "{v}");
    }

    /// Overlapping boxes unioned through `union_all` with the tolerance update in place: the
    /// shared region is not double-counted, so the update did not bend the geometry.
    #[test]
    fn overlapping_boxes_union_all_measures_the_closed_form_with_the_update_in_place() {
        all_fixes();
        let a = make_box([0.0, 0.0, 0.0], [2.0, 1.0, 1.0]).unwrap();
        let b = make_box([1.0, 0.0, 0.0], [2.0, 1.0, 1.0]).unwrap();
        let u = union_all(vec![a, b]).unwrap();
        let v = u.volume(1e-8).unwrap();
        assert!((v - 3.0).abs() < 3.0 * 1e-9, "{v}");
    }

    /// Five overlapping boxes through `union_all`: three pairing levels, one operand carried
    /// across a level unpaired. Each pairwise result gets the tolerance update as it is made,
    /// as smlib's boolean does, so the next level unions repaired operands; the staircase keeps
    /// its closed-form volume (five unit boxes, each overlapping the next by half).
    #[test]
    fn a_five_box_chain_union_all_measures_the_closed_form_with_the_update_per_pair() {
        all_fixes();
        let boxes = (0..5)
            .map(|i| make_box([f64::from(i) * 0.5, 0.0, 0.0], [1.0, 1.0, 1.0]).unwrap())
            .collect();
        let u = union_all(boxes).unwrap();
        let v = u.volume(1e-8).unwrap();
        assert!((v - 3.0).abs() < 3.0 * 1e-9, "{v}");
    }

    /// One body through `union_all` makes no boolean, so the tolerance update does not touch it:
    /// its volume comes back as it went in.
    #[test]
    fn a_single_body_union_all_is_not_repaired() {
        all_fixes();
        let a = make_box([0.0, 0.0, 0.0], [2.0, 1.0, 1.0]).unwrap();
        let u = union_all(vec![a]).unwrap();
        let v = u.volume(1e-8).unwrap();
        assert!((v - 2.0).abs() < 2.0 * 1e-9, "{v}");
    }

    /// Many overlapping boxes through parallel level-by-level `union_all_with(Contract::Proved)`
    /// produce the exact closed-form volume and counts deterministically for even and odd counts.
    #[test]
    fn parallel_union_all_is_exact_and_deterministic() {
        all_fixes();
        for n in [16_u32, 17_u32] {
            let make = || {
                (0..n)
                    .map(|i| make_box([f64::from(i) * 0.5, 0.0, 0.0], [1.0, 1.0, 1.0]).unwrap())
                    .collect::<Vec<_>>()
            };
            let u1 = union_all_with(make(), Contract::Proved).unwrap();
            let u2 = union_all_with(make(), Contract::Proved).unwrap();
            let want = 1.0 + f64::from(n - 1) * 0.5;
            let v1 = u1.volume(1e-8).unwrap();
            let v2 = u2.volume(1e-8).unwrap();
            assert!((v1 - want).abs() < 1e-7, "n={n}: {v1} vs {want}");
            assert_eq!(u1.counts().unwrap(), u2.counts().unwrap());
            assert!((v1 - v2).abs() < 1e-12, "n={n}: {v1} vs {v2}");
        }
    }

    /// Parallel `union_all` stops cleanly and returns `Error::Cancelled` when cancelled.
    #[test]
    fn parallel_union_all_respects_cancellation() {
        all_fixes();
        let boxes: Vec<Body> = (0..12_u32)
            .map(|i| make_box([f64::from(i) * 0.5, 0.0, 0.0], [1.0, 1.0, 1.0]).unwrap())
            .collect();
        let token = solidcore::kernel::CancelToken::new();
        token.cancel();
        let res = crate::cancel::within(&token, || union_all(boxes));
        assert!(matches!(res, Err(Error::Cancelled)), "{res:?}");
    }

    /// `bodies` united as `union_all` pairs them, each pair by [`boolean`] (a boolean every
    /// time, as before solids apart were put side by side): level by level, an odd one carried.
    fn paired_unions(mut level: Vec<Body>) -> Body {
        while level.len() > 1 {
            let mut next = Vec::new();
            let mut it = level.into_iter();
            while let Some(a) = it.next() {
                next.push(match it.next() {
                    Some(b) => boolean(a, b, BooleanOp::Union).unwrap().unwrap(),
                    None => a,
                });
            }
            level = next;
        }
        level.pop().unwrap()
    }

    /// `union_all` of `bodies()` runs `booleans` booleans and makes `apart` unions side by side,
    /// and gives what the pairwise booleans give: the same volume (within the integration's
    /// accuracy), faces, edges and vertices, pieces, and a body the full check passes. Returns
    /// its volume.
    fn same_as_paired_unions(bodies: impl Fn() -> Vec<Body>, booleans: u64, apart: u64) -> f64 {
        use solidcore::kernel::WorkCounters;
        let (operands, again) = (bodies(), bodies());
        let (u, ran) = session::counted(WorkCounters::booleans, || union_all(operands).unwrap());
        let (_, beside) =
            session::counted(WorkCounters::apart_unions, || union_all(again).unwrap());
        assert_eq!(
            (ran, beside),
            (booleans, apart),
            "booleans, unions side by side"
        );
        let want = paired_unions(bodies());
        let (v, w) = (u.volume(1e-10).unwrap(), want.volume(1e-10).unwrap());
        assert!((v - w).abs() <= 1e-9 * w, "volume {v}, pairwise {w}");
        assert_eq!(
            u.counts().unwrap(),
            want.counts().unwrap(),
            "faces, edges, vertices"
        );
        assert_eq!(
            u.solid_count().unwrap(),
            want.solid_count().unwrap(),
            "pieces"
        );
        assert_eq!(u.check(CheckLevel::All).unwrap().failures, 0);
        assert_eq!(want.check(CheckLevel::All).unwrap().failures, 0);
        v
    }

    fn cube(at: [f64; 3]) -> Body {
        make_box(at, [1.0, 1.0, 1.0]).unwrap()
    }

    /// #36862: two unit cubes, the second moved by half along x. The middle of the first's end face
    /// lies in the second, that of its start face clear of it. Each right answer passes at both, one
    /// that lost its part is shown wrong, and a point on both boundaries shows nothing. #35484: a
    /// point clear of both boundaries is known too: (0.7, 0.5, 0.5) is in both cubes, so in their
    /// overlap and not in what is left of the first.
    #[test]
    fn a_point_on_one_boundary_shows_a_result_that_lost_its_part() {
        all_fixes();
        let (a, b) = (cube([0.0; 3]), cube([0.5, 0.0, 0.0]));
        let (inside, clear) = ([1.0, 0.5, 0.5], [0.0, 0.5, 0.5]);
        let refuted = |op, result: Option<&Body>, points: &[[f64; 3]]| {
            refuting_point(&a, &b, op, result, points, 0.0).unwrap()
        };
        for op in [BooleanOp::Union, BooleanOp::Subtract, BooleanOp::Intersect] {
            let right = boolean(a.copy().unwrap(), b.copy().unwrap(), op).unwrap();
            assert_eq!(refuted(op, right.as_ref(), &[inside, clear]), None);
        }
        // the first cube uncut; an overlap and a union that are empty; the first cube for a union
        assert_eq!(
            refuted(BooleanOp::Subtract, Some(&a), &[clear, inside]),
            Some(inside)
        );
        assert_eq!(
            refuted(BooleanOp::Intersect, None, &[clear, inside]),
            Some(inside)
        );
        assert_eq!(
            refuted(BooleanOp::Union, None, &[clear, inside]),
            Some(clear)
        );
        assert_eq!(
            refuted(BooleanOp::Union, Some(&a), &[clear, inside]),
            Some(inside)
        );
        let (both, on_both) = ([0.7, 0.5, 0.5], [0.7, 0.0, 0.5]);
        assert_eq!(
            refuted(BooleanOp::Intersect, None, &[on_both, [3.0; 3]]),
            None
        );
        assert_eq!(
            refuted(BooleanOp::Intersect, None, &[on_both, both]),
            Some(both)
        );
        assert_eq!(
            refuted(BooleanOp::Subtract, Some(&a), &[on_both, both]),
            Some(both)
        );
        // #41551: a point that shows nothing does not show that a result is right either
        let right = |result: Option<&Body>, points: &[[f64; 3]]| {
            right_at_every_point(&a, &b, BooleanOp::Intersect, result, points).unwrap()
        };
        let made = boolean(a.copy().unwrap(), b.copy().unwrap(), BooleanOp::Intersect).unwrap();
        assert!(right(made.as_ref(), &[inside, clear, both]));
        assert!(!right(made.as_ref(), &[inside, on_both]));
        assert!(!right(None, &[clear, inside]));
    }

    /// tangency-labs/solidcraft#39348: the start face of two joined cubes, moved in by a hundredth, is
    /// that face for a point on it where walls may lie two hundredths off, and no nearer than it is.
    /// Moved in by a tenth it is not, nor is a body with nothing there.
    #[test]
    fn a_wall_within_reach_of_where_it_belongs_shows_nothing() {
        all_fixes();
        let (a, b) = (cube([0.0; 3]), cube([0.5, 0.0, 0.0]));
        let start = [0.0, 0.5, 0.5];
        let refuted = |moved: f64, reach: f64| {
            let result = make_box([moved, 0.0, 0.0], [1.5 - moved, 1.0, 1.0]).unwrap();
            refuting_point(&a, &b, BooleanOp::Union, Some(&result), &[start], reach).unwrap()
        };
        assert_eq!(refuted(0.01, 0.0), Some(start));
        assert_eq!(refuted(0.01, 0.005), Some(start));
        assert_eq!(refuted(0.01, 0.02), None);
        assert_eq!(refuted(0.1, 0.02), Some(start));
        let empty = refuting_point(&a, &b, BooleanOp::Union, None, &[start], 0.02).unwrap();
        assert_eq!(empty, Some(start));
    }

    /// A 50 x 50 x 10 plate and 25 pegs (radius 2, height 12 from z = 8) on a 10 mm grid: each
    /// peg stands in the plate and meets no other. Hub-and-spoke batching combines all 25 apart
    /// pegs side by side first (24 apart unions) and runs a single boolean against the plate,
    /// where blind sequential pairing took 5 booleans and 20 apart unions (#21438). Each peg adds
    /// its 10 mm above the plate: 25000 + 25 pi 2^2 10.
    #[test]
    fn pegs_on_a_plate_take_one_boolean_per_level() {
        all_fixes();
        let bodies = || {
            let mut b = vec![make_box([0.0, 0.0, 0.0], [50.0, 50.0, 10.0]).unwrap()];
            for i in 0..5 {
                for j in 0..5 {
                    let at = [10.0 * f64::from(i) + 5.0, 10.0 * f64::from(j) + 5.0, 8.0];
                    b.push(make_cylinder(at, 2.0, 12.0).unwrap());
                }
            }
            b
        };
        let v = same_as_paired_unions(bodies, 1, 24);
        let want = 25_000.0 + 25.0 * std::f64::consts::PI * 4.0 * 10.0;
        assert!((v - want).abs() <= 1e-9 * want, "{v} {want}");
    }

    /// Ten cylinders that meet nothing are one body of ten pieces with no boolean.
    #[test]
    fn solids_all_apart_join_without_a_boolean() {
        all_fixes();
        let bodies = || {
            (0..10)
                .map(|i| make_cylinder([10.0 * f64::from(i), 0.0, 0.0], 2.0, 5.0).unwrap())
                .collect()
        };
        let v = same_as_paired_unions(bodies, 0, 9);
        let want = 10.0 * std::f64::consts::PI * 4.0 * 5.0;
        assert!((v - want).abs() <= 1e-9 * want, "{v} {want}");
    }

    /// Four fins whose inner ends overlap each other inside a hub (#15913's shape): no pair is
    /// apart, so every union is a boolean, as before. The pairwise booleans are the reference.
    #[test]
    fn fins_meeting_each_other_inside_a_hub_are_all_united_by_booleans() {
        all_fixes();
        let bodies = || {
            vec![
                make_cylinder([0.0, 0.0, 0.0], 10.0, 10.0).unwrap(),
                make_box([-1.0, -0.5, 2.0], [21.0, 1.0, 6.0]).unwrap(),
                make_box([-20.0, -0.5, 2.0], [21.0, 1.0, 6.0]).unwrap(),
                make_box([-0.5, -1.0, 2.0], [1.0, 21.0, 6.0]).unwrap(),
                make_box([-0.5, -20.0, 2.0], [1.0, 21.0, 6.0]).unwrap(),
            ]
        };
        same_as_paired_unions(bodies, 4, 0);
    }

    /// A unit cube touching another at a face, an edge or a vertex is not apart from it, so they
    /// are united by a boolean. A third cube far from both then goes beside them with no boolean,
    /// except after the edge: two cubes along an edge share an edge of four faces, which the
    /// boolean's manifold test refuses (it takes its non-manifold path for them), so the far cube
    /// is united with them by a boolean, as before. Two cubes at a vertex share no edge and pass
    /// that test.
    #[test]
    fn solids_touching_at_a_face_an_edge_or_a_vertex_are_united_by_a_boolean() {
        all_fixes();
        for (touching, booleans) in [
            ([1.0, 0.0, 0.0], 1),
            ([1.0, 1.0, 0.0], 2),
            ([1.0, 1.0, 1.0], 1),
        ] {
            let bodies = || vec![cube([0.0; 3]), cube(touching), cube([5.0, 0.0, 0.0])];
            let v = same_as_paired_unions(bodies, booleans, 2 - booleans);
            assert!((v - 3.0).abs() <= 3e-9, "{touching:?}: {v}");
        }
    }

    /// A cube inside a larger one is not apart from it: they are united by a boolean (the
    /// larger whole), and a cube far from both then goes beside it with none.
    #[test]
    fn a_solid_inside_another_is_united_with_it_by_a_boolean() {
        all_fixes();
        let bodies = || {
            vec![
                make_box([0.0; 3], [4.0, 4.0, 4.0]).unwrap(),
                cube([1.0, 1.0, 1.0]),
                cube([10.0, 0.0, 0.0]),
            ]
        };
        let v = same_as_paired_unions(bodies, 1, 1);
        assert!((v - 65.0).abs() <= 65e-9, "{v}");
    }

    /// The pegs under the proved contract (as an extrude of many profiles unites them): the
    /// two pegs paired with each other go side by side and get the tolerance update as a
    /// boolean's result does; the result is proved a solid.
    #[test]
    fn pegs_on_a_plate_under_the_proved_contract() {
        all_fixes();
        let mut bodies = vec![make_box([0.0, 0.0, 0.0], [30.0, 10.0, 10.0]).unwrap()];
        for i in 0..3 {
            bodies.push(make_cylinder([10.0 * f64::from(i) + 5.0, 5.0, 8.0], 2.0, 12.0).unwrap());
        }
        let (u, ran) = session::counted(solidcore::kernel::WorkCounters::booleans, || {
            union_all_with(bodies, Contract::Proved).unwrap()
        });
        assert_eq!(ran, 2);
        let want = 3000.0 + 3.0 * std::f64::consts::PI * 4.0 * 10.0;
        let v = u.volume(1e-10).unwrap();
        assert!((v - want).abs() <= 1e-9 * want, "{v} {want}");
        assert_eq!(u.check(CheckLevel::All).unwrap().failures, 0);
    }

    /// Copies of `a` and `b`: whether the kernel proves them apart, and, when it does, their
    /// union by each route, side by side ([`union_if_apart`]) and by `SmApiBoolean` on fresh
    /// copies, each with its record.
    fn both_routes(a: &Body, b: &Body) -> Option<[(Body, Record); 2]> {
        let route = |beside: bool| {
            let d = run_on("both_routes", &[("a", a), ("b", b)], |k| {
                let ca = read_locked(a, |a| brep_copy(k, a))?;
                let cb = read_locked(b, |b| brep_copy(k, b))?;
                let united = match union_if_apart(k, ca, cb)? {
                    Apart::United(r) => *r,
                    Apart::NotProved(..) => return Ok(Done::Empty),
                };
                let r = if beside {
                    united
                } else {
                    let ca = read_locked(a, |a| brep_copy(k, a))?;
                    let cb = read_locked(b, |b| brep_copy(k, b))?;
                    sm::boolean(k, ca, cb, BooleanOperation::Union)?.result
                };
                Ok(Done::Body(Box::new(r), None))
            })
            .unwrap();
            result(d, Ok(None)).unwrap().map(|u| {
                let record = u.to_record().unwrap().0;
                (u, record)
            })
        };
        Some([route(true)?, route(false)?])
    }

    fn moved(b: Body, by: [f64; 3]) -> Body {
        let [x, y, z] = by;
        b.transform(&[
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [x, y, z, 1.0],
        ])
        .unwrap();
        b
    }

    /// A 10 mm cube with a 6 mm cavity in its middle (two shells, one region of material).
    fn hollow_cube(at: [f64; 3]) -> Body {
        let outer = make_box(at, [10.0; 3]).unwrap();
        let inner = make_box([at[0] + 2.0, at[1] + 2.0, at[2] + 2.0], [6.0; 3]).unwrap();
        boolean(outer, inner, BooleanOp::Subtract).unwrap().unwrap()
    }

    /// A unit cube whose B-rep, edges and vertices all have tolerance `tolerance`.
    fn cube_at_tolerance(at: [f64; 3], tolerance: f64) -> Body {
        let (mut r, _) = cube(at).to_record().unwrap();
        r.tolerance = tolerance;
        r.edges.iter_mut().for_each(|e| e.tolerance = tolerance);
        r.vertices.iter_mut().for_each(|v| v.tolerance = tolerance);
        Body::from_record(&r, true).unwrap().0
    }

    /// A unit cube at body tolerance `body`, the four edges of its bottom bowed 0.03 up off the
    /// bottom's plane, at tolerance `wide` with their corners, as a file whose edges lie off
    /// their faces is read. (A wide tolerance on an edge with no gap says nothing: the boolean
    /// measures it again and gives it a small one.)
    fn cube_with_wide_edges(at: [f64; 3], body: f64, wide: f64) -> Body {
        let (mut r, _) = cube_at_tolerance(at, body).to_record().unwrap();
        let bottom = |p: [f64; 3]| (p[2] - at[2]).abs() < 1e-9;
        let points: Vec<[f64; 3]> = r.vertices.iter().map(|v| v.point).collect();
        for e in &mut r.edges {
            let [p, q] = e.vertices.map(|v| points[v as usize]);
            if bottom(p) && bottom(q) {
                let mid = [(p[0] + q[0]) / 2.0, (p[1] + q[1]) / 2.0, p[2] + 0.06];
                let [t0, t1] = e.interval;
                e.curve = solidcore_record::brep::Curve::Spline {
                    knots: vec![t0, t0, t0, t1, t1, t1],
                    points: vec![p, mid, q],
                };
                e.nurbs = None;
                e.tolerance = wide;
            }
        }
        r.vertices
            .iter_mut()
            .filter(|v| bottom(v.point))
            .for_each(|v| v.tolerance = wide);
        Body::from_record(&r, true).unwrap().0
    }

    /// A cube read at 0.003 with edges 0.08 wide stands through the top of a 10 x 10 x 10 box at
    /// the default 0.00002, half in it: box less cube 999.5, both 0.5, either 1000.5, whichever
    /// comes first. With the box first the result had the box's tolerance and the cube's edges,
    /// which the check refuses (tangency-labs/solidcraft#32173).
    #[test]
    fn edges_as_wide_as_an_operand_allows_pass_the_check_in_the_result() {
        all_fixes();
        let block = || make_box([0.0; 3], [10.0; 3]).unwrap();
        let part = || cube_with_wide_edges([4.5, 4.5, 9.5], 0.003, 0.08);
        assert_eq!(part().check(CheckLevel::All).unwrap().failures, 0);
        for (name, made, volume) in [
            (
                "box - part",
                boolean(block(), part(), BooleanOp::Subtract),
                999.5,
            ),
            (
                "part - box",
                boolean(part(), block(), BooleanOp::Subtract),
                0.5,
            ),
            (
                "box & part",
                boolean(block(), part(), BooleanOp::Intersect),
                0.5,
            ),
            ("copies &", intersect_copies(&block(), &part()), 0.5),
            (
                "box + part",
                boolean(block(), part(), BooleanOp::Union),
                1000.5,
            ),
            ("copies +", union_copies(&block(), &part()), 1000.5),
            ("all", union_all(vec![block(), part()]).map(Some), 1000.5),
        ] {
            let r = made.unwrap().unwrap();
            let check = r.check(CheckLevel::All).unwrap();
            assert_eq!(check.failures, 0, "{name}: {check}");
            let v = r.volume(1e-6).unwrap();
            assert!((v - volume).abs() < 1e-6, "{name}: {v}");
        }
    }

    /// A tolerance neither operand's allows is not covered: a cube at 0.00002 with edges 0.08 wide
    /// fails the check by itself, and so does a box cut by it.
    #[test]
    fn edges_wider_than_their_own_body_allows_still_fail_the_check() {
        all_fixes();
        let block = make_box([0.0; 3], [10.0; 3]).unwrap();
        let bad = cube_with_wide_edges([4.5, 4.5, 9.5], 2e-5, 0.08);
        assert!(bad.check(CheckLevel::All).unwrap().failures > 0);
        let refused = match boolean(block, bad, BooleanOp::Subtract) {
            Ok(Some(r)) => r.check(CheckLevel::All).unwrap().failures > 0,
            Ok(None) => false,
            Err(_) => true,
        };
        assert!(refused);
    }

    /// A 20 mm cube at `at` with body tolerance 1e-4, each of its edges bowed out by `bow` in the
    /// plane of one of its two faces (so it lies `bow` off the other), at a tolerance a
    /// thousandth over `2 bow` with its corners: a record's tolerance is twice the kernel's, so
    /// each edge just covers its gap, as a file read at 1e-4 gives it.
    fn cube_with_bowed_edges(at: [f64; 3], bow: f64) -> Body {
        let (mut r, _) = make_box(at, [20.0; 3]).unwrap().to_record().unwrap();
        let points: Vec<[f64; 3]> = r.vertices.iter().map(|v| v.point).collect();
        let width = 2.002 * bow;
        for e in &mut r.edges {
            let [p, q] = e.vertices.map(|v| points[v as usize]);
            let across = usize::from((p[0] - q[0]).abs() > 1.0);
            let out = if p[across] > at[across] + 10.0 {
                bow
            } else {
                -bow
            };
            // the middle control point of a parabola lies twice as far out as its middle
            let mut mid = [0, 1, 2].map(|i| (p[i] + q[i]) / 2.0);
            mid[across] += 2.0 * out;
            let [t0, t1] = e.interval;
            e.curve = solidcore_record::brep::Curve::Spline {
                knots: vec![t0, t0, t0, t1, t1, t1],
                points: vec![p, mid, q],
            };
            e.nurbs = None;
            e.tolerance = width;
        }
        r.vertices.iter_mut().for_each(|v| v.tolerance = width);
        r.tolerance = 1e-4;
        Body::from_record(&r, true).unwrap().0
    }

    /// A 20 mm cube whose edges bow 0.0363, 0.02 or 0.006 mm off a face, each just covered by
    /// its own tolerance, stands with one corner 12 x 11 x 10 mm deep in a 20 mm box: box less
    /// cube 8000 - 1320 = 6680, both 1320, either 8000 + 8000 - 1320 = 14680. A trim built on an
    /// edge raises it to twice its gap, past what the box's 2e-5 (and at 0.0363 the cube's 1e-4)
    /// allows, and the check refused the result (tangency-labs/solidcraft#38224). The result's
    /// tolerance now allows that edge.
    ///
    /// No edge comes out wider than twice what it went in with: its width going in is a
    /// thousandth over its gap (`2.002 bow` in a record, which holds twice the kernel's
    /// tolerance), and a trim raises it to twice the gap, `4 bow` in a record, once; the next
    /// trim finds that wide enough.
    ///
    /// Bound on the volume: a bow moves a face's outline by `bow` at most, so the areas of the
    /// faces across one axis by `bow` times the length of the edges round them, and the volume by
    /// that times the result's length on the axis. The edges the result can have on the cube are
    /// its own, 240 long, and as much again for the crossing; the result is 30 long at most:
    /// `480 x 30 = 14400` bows. For the shared corner, `4 x (12 + 11 + 10) x 12 = 1584` bows.
    #[test]
    fn an_edge_that_covers_its_gap_is_allowed_twice_its_width_after_a_boolean() {
        use BooleanOp::{Intersect, Subtract, Union};
        all_fixes();
        let block = || make_box([0.0; 3], [20.0; 3]).unwrap();
        let mut wrong = Vec::new();
        for (bow, box_first, op, volume, within) in [
            (0.0363, true, Subtract, 6680.0, 14400.0),
            (0.0363, true, Intersect, 1320.0, 1584.0),
            (0.0363, true, Union, 14680.0, 14400.0),
            (0.0363, false, Subtract, 6680.0, 14400.0),
            (0.0363, false, Intersect, 1320.0, 1584.0),
            (0.0363, false, Union, 14680.0, 14400.0),
            (0.02, true, Subtract, 6680.0, 14400.0),
            (0.02, true, Intersect, 1320.0, 1584.0),
            (0.006, true, Subtract, 6680.0, 14400.0),
            (0.006, true, Union, 14680.0, 14400.0),
        ] {
            let what = format!("{op:?}, bow {bow}, box first {box_first}");
            let part = cube_with_bowed_edges([8.0, 9.0, 10.0], bow);
            assert_eq!(part.check(CheckLevel::All).unwrap().failures, 0, "{what}");
            let (a, b) = if box_first {
                (block(), part)
            } else {
                (part, block())
            };
            let r = match boolean(a, b, op) {
                Ok(Some(r)) => r,
                Ok(None) => {
                    wrong.push(format!("{what}: nothing left"));
                    continue;
                }
                Err(e) => {
                    wrong.push(format!("{what}: {e}"));
                    continue;
                }
            };
            let check = r.check(CheckLevel::All).unwrap();
            let v = r.volume(1e-6).unwrap();
            let (record, _) = r.to_record().unwrap();
            let widest = record.edges.iter().map(|e| e.tolerance).fold(0.0, f64::max);
            if check.failures > 0 || (v - volume).abs() > within * bow || widest > 2.0 * 2.002 * bow
            {
                wrong.push(format!("{what}: {v}, widest edge {widest}, {check}"));
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
        // a union of a list, whose pairs' results are one another's operands
        let part = cube_with_bowed_edges([8.0, 9.0, 10.0], 0.0363);
        let all = union_all(vec![block(), part]).unwrap();
        let check = all.check(CheckLevel::All).unwrap();
        assert_eq!(check.failures, 0, "{check}");
        let v = all.volume(1e-6).unwrap();
        assert!((v - 14680.0).abs() < 14400.0 * 0.0363, "{v}");
    }

    /// The vertices of a record as points, sorted, with their tolerances.
    fn sorted_vertices(r: &Record) -> Vec<([f64; 3], f64)> {
        let mut v: Vec<([f64; 3], f64)> =
            r.vertices.iter().map(|v| (v.point, v.tolerance)).collect();
        v.sort_by(|p, q| {
            p.0.iter()
                .zip(&q.0)
                .map(|(a, b)| a.total_cmp(b))
                .find(|o| o.is_ne())
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        v
    }

    /// Solids apart united side by side and by a boolean give the same body, its entities in
    /// another order: the boolean copies the second operand's faces one by one, the side by
    /// side union copies its topology as it stands. The same faces, edges and vertices, the
    /// same vertices bit for bit near the origin (more than 1000 from it the boolean works on
    /// the operands moved near the origin and back, so to the rounding of that move), the same
    /// volume and area, and a body the full check passes. Boxes, a cylinder and a sphere, a
    /// cone and a torus, two swept parts of B-spline faces, and a hollow cube first and second
    /// (its cavity's shell copied, and set void again by nesting).
    #[test]
    fn solids_apart_united_side_by_side_are_what_a_boolean_gives() {
        all_fixes();
        let hoop = || {
            Body::from_smb(
                include_bytes!("../tests/data/issue_20408_hoop.smb").to_vec(),
                false,
            )
            .unwrap()
        };
        let pairs: Vec<(&str, Body, Body)> = vec![
            ("boxes", cube([0.0; 3]), cube([3.0, 0.0, 0.0])),
            (
                "cylinder and sphere",
                make_cylinder([0.0; 3], 2.0, 5.0).unwrap(),
                crate::make_sphere([10.0, 0.0, 0.0], 3.0).unwrap(),
            ),
            (
                "cone and torus",
                crate::make_cone([0.0; 3], 2.0, 1.0, 4.0).unwrap(),
                crate::make_torus([0.0, 20.0, 0.0], 5.0, 1.0).unwrap(),
            ),
            ("swept parts", hoop(), moved(hoop(), [0.0, 0.0, 100.0])),
            (
                "a hollow cube and a cube",
                hollow_cube([0.0; 3]),
                cube([20.0, 0.0, 0.0]),
            ),
            (
                "boxes far from the origin",
                cube([5000.0, 0.0, 0.0]),
                cube([5003.0, 0.0, 0.0]),
            ),
        ];
        for (name, a, b) in pairs {
            let Some([(beside, br), (merged, mr)]) = both_routes(&a, &b) else {
                panic!("{name}: not proved apart");
            };
            assert_eq!(beside.counts().unwrap(), merged.counts().unwrap(), "{name}");
            assert_eq!(
                (br.regions.len(), br.shells.len()),
                (mr.regions.len(), mr.shells.len()),
                "{name}: regions, shells"
            );
            let (vb, vm) = (sorted_vertices(&br), sorted_vertices(&mr));
            if name.ends_with("origin") {
                for ((p, _), (q, _)) in vb.iter().zip(&vm) {
                    assert!(
                        p.iter().zip(q).all(|(x, y)| (x - y).abs() <= 1e-9),
                        "{name}: {p:?} {q:?}"
                    );
                }
            } else {
                assert_eq!(vb, vm, "{name}: vertices");
            }
            let (v, w) = (beside.volume(1e-10).unwrap(), merged.volume(1e-10).unwrap());
            assert!((v - w).abs() <= 1e-12 * w, "{name}: volume {v} {w}");
            let (s, t) = (beside.area(1e-10).unwrap(), merged.area(1e-10).unwrap());
            assert!((s - t).abs() <= 1e-12 * t, "{name}: area {s} {t}");
            assert_eq!(
                beside.solid_count().unwrap(),
                merged.solid_count().unwrap(),
                "{name}"
            );
            assert_eq!(beside.check(CheckLevel::All).unwrap().failures, 0, "{name}");
        }
    }

    /// Two unit cubes are proved apart only past the margin, the larger intersection tolerance of
    /// the two (twice the zone tolerance, 2e-5 at the default 1e-5), over boxes already grown by
    /// the zone tolerance of twice each entity's tolerance (2e-5 each side): a gap of 1e-3 is
    /// apart, one of 4e-5 (no more than the grown boxes' 4e-5 overlap) and a face shared are not.
    #[test]
    fn solids_are_proved_apart_only_past_their_tolerances() {
        all_fixes();
        for (gap, apart) in [(1e-3, true), (4e-5, false), (0.0, false)] {
            let a = cube([0.0; 3]);
            let b = cube([1.0 + gap, 0.0, 0.0]);
            assert_eq!(both_routes(&a, &b).is_some(), apart, "gap {gap}");
        }
    }

    /// `b` turned by `degrees` about x, then by 37 degrees about z.
    fn turned(b: Body, degrees: f64) -> Body {
        let ((s, c), (t, d)) = (sin_cos(degrees), sin_cos(37.0));
        b.transform(&[
            [d, t, 0.0, 0.0],
            [-t * c, d * c, s, 0.0],
            [t * s, -d * s, c, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ])
        .unwrap();
        b
    }

    /// The sine and cosine of `degrees`.
    #[allow(clippy::disallowed_methods)]
    fn sin_cos(degrees: f64) -> (f64, f64) {
        let a = degrees / 180.0 * std::f64::consts::PI;
        (solidcore::math::det::sin(a), solidcore::math::det::cos(a))
    }

    const TILTS: [f64; 4] = [0.001, 23.0, 45.0, 89.9];

    /// Two bodies side by side on a turned plane, whose boxes along the world's axes overlap, are
    /// proved apart along a direction of their own, and their union side by side is the one the
    /// boolean gives, bit for bit and in the same order: pins of radius 1 with 0.2 between them
    /// (whose control points overlap at 45 degrees to the grid), cutters ten times as deep, a pin
    /// beside a post, cones, and two holes of a ring towards its axis.
    #[test]
    fn solids_side_by_side_on_a_turned_plane_are_proved_apart() {
        all_fixes();
        let post = |x: f64, y: f64| make_box([x, y, 0.0], [1.0, 1.0, 3.0]).unwrap();
        let pin = |x: f64, y: f64, h: f64| make_cylinder([x, y, 0.0], 1.0, h).unwrap();
        let spoke = |degrees: f64| {
            let b = make_cylinder([0.0, 0.0, 4.0], 0.5, 9.0).unwrap();
            let (s, c) = sin_cos(degrees);
            b.transform(&[
                [c, 0.0, -s, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [s, 0.0, c, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ])
            .unwrap();
            b
        };
        let across = 2.2 * std::f64::consts::FRAC_1_SQRT_2;
        let pairs = || {
            vec![
                ("pins", pin(0.0, 0.0, 1.0), pin(2.2, 0.0, 1.0)),
                ("pins across", pin(0.0, 0.0, 3.0), pin(across, across, 3.0)),
                ("deep cutters", pin(0.0, 0.0, 10.0), pin(0.0, 2.2, 10.0)),
                ("a pin and a post", pin(0.0, 0.0, 3.0), post(1.2, -0.5)),
                (
                    "cones",
                    crate::make_cone([0.0; 3], 1.0, 0.5, 4.0).unwrap(),
                    { crate::make_cone([2.2, 0.0, 0.0], 1.0, 0.5, 4.0).unwrap() },
                ),
                ("spokes", spoke(0.0), spoke(20.0)),
            ]
        };
        for tilt in TILTS {
            for (name, a, b) in pairs() {
                let (a, b) = (turned(a, tilt), turned(b, tilt));
                let Some([(beside, br), (_, mr)]) = both_routes(&a, &b) else {
                    panic!("{name} at {tilt}: not proved apart");
                };
                assert!(
                    br == mr,
                    "{name} at {tilt}: another body than the boolean's"
                );
                assert_eq!(beside.check(CheckLevel::All).unwrap().failures, 0, "{name}");
            }
        }
    }

    /// On a turned plane as on a level one, pins nearer than the tolerances, touching or
    /// overlapping are not proved apart, and pins 1e-3 apart are.
    #[test]
    fn turned_pins_are_proved_apart_only_past_their_tolerances() {
        all_fixes();
        for tilt in TILTS {
            for (gap, apart) in [(1e-3, true), (4e-5, false), (5e-6, false), (0.0, false)]
                .into_iter()
                .chain([(-0.1, false)])
            {
                let pin = |x: f64| turned(make_cylinder([x, 0.0, 0.0], 1.0, 2.0).unwrap(), tilt);
                let proved = both_routes(&pin(0.0), &pin(2.0 + gap)).is_some();
                assert_eq!(proved, apart, "gap {gap} at {tilt} degrees");
            }
        }
    }

    /// 25 pins on a turned plane take no boolean, and with one of them moved into its neighbour
    /// only the one pair of groups that holds the two takes one: 24 pieces of pi r^2 h, less the
    /// lens two circles of radius r at distance r have in common,
    /// r^2 (2 pi / 3 - sin 60 degrees).
    #[test]
    fn one_overlapping_pair_in_a_turned_pattern_takes_one_boolean() {
        use solidcore::kernel::WorkCounters;
        all_fixes();
        let pins = |tilt: f64, moved: bool| -> Vec<Body> {
            (0..25)
                .map(|i| {
                    let (x, y) = (f64::from(i % 5) * 2.5, f64::from(i / 5) * 2.5);
                    let x = if moved && i == 12 { x + 1.5 } else { x };
                    turned(make_cylinder([x, y, 0.0], 1.0, 2.0).unwrap(), tilt)
                })
                .collect()
        };
        let pi = std::f64::consts::PI;
        let lens = 2.0 * pi / 3.0 - sin_cos(60.0).0;
        for tilt in TILTS {
            for (moved, pieces, want) in
                [(false, 25, 50.0 * pi), (true, 24, 50.0 * pi - 2.0 * lens)]
            {
                let operands = pins(tilt, moved);
                let (u, ran) =
                    session::counted(WorkCounters::booleans, || union_all(operands).unwrap());
                assert_eq!(ran, u64::from(moved), "booleans at {tilt} degrees");
                assert_eq!(u.solid_count().unwrap(), pieces);
                let v = u.volume(1e-10).unwrap();
                assert!(
                    (v - want).abs() <= 1e-9 * want,
                    "{tilt} degrees: {v} {want}"
                );
                assert_eq!(u.check(CheckLevel::All).unwrap().failures, 0);
            }
        }
    }

    /// Cubes 2 mm apart at B-rep tolerances 1e-4 and 1e-5 are not put side by side: the second
    /// cube's faces and edges would sit in a B-rep of the first's tolerance below it, which the
    /// check refuses (`SmBrep` tests #6 and #60), where a boolean reconciles the two. Their union
    /// is a boolean, as before, and passes the check.
    #[test]
    fn solids_at_different_tolerances_are_united_by_a_boolean() {
        all_fixes();
        let a = cube_at_tolerance([0.0; 3], 1e-4);
        let b = cube([3.0, 0.0, 0.0]);
        assert!(both_routes(&a, &b).is_none());
        let (u, ran) = session::counted(solidcore::kernel::WorkCounters::booleans, || {
            union_all(vec![a, b]).unwrap()
        });
        assert_eq!(ran, 1);
        assert_eq!(u.check(CheckLevel::All).unwrap().failures, 0);
    }

    /// A cube in the cavity of a hollow cube lies inside the hollow cube's outer shell box, so
    /// it is not apart from it: a boolean unites them, as before, and the far cube then goes
    /// beside them. 1000 - 216 + 1 + 1.
    #[test]
    fn a_solid_in_the_cavity_of_another_is_united_with_it_by_a_boolean() {
        all_fixes();
        let bodies = || {
            vec![
                hollow_cube([0.0; 3]),
                cube([4.5; 3]),
                cube([30.0, 0.0, 0.0]),
            ]
        };
        let v = same_as_paired_unions(bodies, 1, 1);
        assert!((v - 786.0).abs() <= 786e-9, "{v}");
    }

    /// A 10 mm cube with the three edges at its origin corner rounded r 2: the corner is a ball
    /// patch, a surface with no certified box here, so the cube is proved apart from nothing,
    /// not even a cube 20 mm away, and their union is a boolean, as before; the same cube
    /// unrounded is proved apart from it.
    #[test]
    fn a_solid_with_a_face_without_a_certified_box_is_proved_apart_from_nothing() {
        use solidcore::geom::vector3d::Point3;
        use solidcore::query::api_queries::edge_closest_point;
        all_fixes();
        let block = make_box([0.0; 3], [10.0, 10.0, 10.0]).unwrap();
        let edges: Vec<usize> = {
            let k = Kernel::default();
            let b = block.lock();
            [[5.0, 0.0, 0.0], [0.0, 5.0, 0.0], [0.0, 0.0, 5.0]]
                .iter()
                .map(|p| {
                    let p = Point3::new(p[0], p[1], p[2]);
                    b.edge_list()
                        .iter()
                        .position(|&e| {
                            edge_closest_point(&k, &b, e, p)
                                .is_ok_and(|c| c.closest.distance < 1e-9)
                        })
                        .unwrap()
                })
                .collect()
        };
        crate::blend(
            &block,
            crate::Blend::Round,
            &edges,
            &[2.0; 3],
            &[],
            crate::Corners::Filled,
        )
        .unwrap();
        let record = block.to_record().unwrap().0;
        assert!(
            record.faces.iter().any(|f| matches!(
                f.surface,
                solidcore_record::brep::Surface::BallPatch { .. }
                    | solidcore_record::brep::Surface::Blend { .. }
            )),
            "{:?}",
            record.faces.iter().map(|f| &f.surface).collect::<Vec<_>>()
        );
        assert!(both_routes(&block, &cube([30.0, 0.0, 0.0])).is_none());
        // the same cube unrounded is proved apart from it: the ball patch is the reason
        let plain = make_box([0.0; 3], [10.0, 10.0, 10.0]).unwrap();
        assert!(both_routes(&plain, &cube([30.0, 0.0, 0.0])).is_some());
    }

    /// A boolean that fails hands the failure callback its operands as they came in, not the
    /// empty bodies the kernel leaves once it has taken them.
    #[test]
    fn a_failed_boolean_reports_its_operands_as_they_came() {
        type Seen = Vec<(&'static str, std::result::Result<Vec<u8>, String>)>;
        let _turn = session::tests::HOOKED
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        all_fixes();
        let seen: Arc<Mutex<Seen>> = Arc::default();
        let s = Arc::clone(&seen);
        set_failure_hook(Some(Arc::new(move |f: &Failure<'_>| {
            if f.call == "SmApiBoolean" {
                s.lock().unwrap().extend(f.inputs.iter().cloned());
            }
        })));
        let a = make_box([0.0, 0.0, 0.0], [1.0, 2.0, 3.0]).unwrap();
        // an operand with a face without its surface: the kernel refuses it
        let b = make_box([0.5, 0.5, 0.5], [1.0, 1.0, 1.0]).unwrap();
        {
            let mut k = b.lock();
            let f = *k.face_list().first().unwrap();
            k.face_mut(f).unwrap().surface = None;
        }
        let r = boolean(a, b, BooleanOp::Union);
        set_failure_hook(None);
        assert!(r.is_err(), "{r:?}");
        let seen = seen.lock().unwrap();
        assert_eq!(seen.len(), 2, "{seen:?}");
        assert_eq!(seen[0].0, "a");
        let back = Body::from_smb(seen[0].1.clone().unwrap(), false).unwrap();
        assert_eq!(back.counts().unwrap(), [6, 12, 8]);
    }

    #[test]
    fn intersect_copies_measures_overlap_clears_flush_contact_and_keeps_inputs() {
        all_fixes();
        let a = cube([0.0, 0.0, 0.0]);
        let overlap = cube([0.5, 0.0, 0.0]);
        let flush = cube([1.0, 0.0, 0.0]);
        let apart = cube([5.0, 0.0, 0.0]);

        let hit = intersect_copies(&a, &overlap).unwrap().unwrap();
        assert!((hit.volume(1e-10).unwrap() - 0.5).abs() < 1e-9);
        assert!(intersect_copies(&a, &flush).unwrap().is_none());
        assert!(intersect_copies(&a, &apart).unwrap().is_none());
        // Both input bodies remain intact after every call.
        assert!((a.volume(1e-10).unwrap() - 1.0).abs() < 1e-9);
        assert!((overlap.volume(1e-10).unwrap() - 1.0).abs() < 1e-9);
        assert!((flush.volume(1e-10).unwrap() - 1.0).abs() < 1e-9);
    }

    /// solidcraft#37976: a result that is the first operand whole is refuted by a vertex of the
    /// second strictly inside it, and by none that lies outside it, on its boundary or no deeper
    /// in it than the skin a boolean drops. A result with a face of its own is not looked at.
    #[test]
    fn a_whole_first_operand_is_refuted_by_a_tool_vertex_inside_it() {
        all_fixes();
        let block = make_box([0.0; 3], [4.0; 3]).unwrap();
        // the tool's lowest z: its lower corners lie this high, inside the block's outline
        let missed = |z: f64, op: BooleanOp, slots: Option<u32>| {
            let tool = make_box([1.0, 1.0, z], [1.0, 1.0, 8.0]).unwrap();
            session::run("tool_missed", |k| {
                let a = block.lock();
                let b = tool.lock();
                let own = a.faces().ids().map(|f| f.index() + 1).max().unwrap();
                let w = Witnesses::of(k, &a, &b, op, Expect::SOLID)?;
                Ok(Some(match w.missed(k, &a, slots.unwrap_or(own))? {
                    Some(Error::ToolMissed { at }) => Some(at),
                    _ => None,
                }))
            })
            .unwrap()
            .unwrap()
        };
        for op in [BooleanOp::Subtract, BooleanOp::Intersect] {
            let at = missed(3.0, op, None).unwrap();
            assert!((at[2] - 3.0).abs() < 1e-12, "{at:?}");
            assert_eq!(missed(4.0, op, None), None, "on the block's top");
            assert_eq!(missed(5.0, op, None), None, "over the block");
            // #34750: a boolean drops a skin this thin, so it shows nothing
            assert_eq!(missed(4.0 - 2.5e-5, op, None), None, "a skin under it");
            assert!(missed(4.0 - 1e-4, op, None).is_some(), "past a skin");
            assert_eq!(
                missed(3.0, op, Some(1)),
                None,
                "a result with its own faces"
            );
        }
        assert_eq!(missed(3.0, BooleanOp::Union, None), None);
    }

    /// solidcraft#31834: an intersection that is the first operand whole is refuted by a vertex of
    /// its own outside the second, and by none that stands out of it by no more than the skin a
    /// boolean drops. A difference is not: its first operand lies outside the second.
    #[test]
    fn a_whole_first_operand_is_no_intersection_where_it_leaves_the_tool() {
        all_fixes();
        let block = make_box([0.0; 3], [4.0; 3]).unwrap();
        // the tool holds the block up to this height, a tenth of the block's length clear of it
        let left = |top: f64, op: BooleanOp| {
            let tool = make_box([-0.4, -0.4, -0.4], [4.8, 4.8, top + 0.4]).unwrap();
            session::run("leaves_tool", |k| {
                let a = block.lock();
                let b = tool.lock();
                let own = a.faces().ids().map(|f| f.index() + 1).max().unwrap();
                let w = Witnesses::of(k, &a, &b, op, Expect::SOLID)?;
                Ok(Some(match w.missed(k, &a, own)? {
                    Some(Error::IntersectionLeavesTool { at }) => Some(at),
                    _ => None,
                }))
            })
            .unwrap()
            .unwrap()
        };
        for top in [3.0, 4.0 - 1e-4] {
            let at = left(top, BooleanOp::Intersect).unwrap();
            assert!((at[2] - 4.0).abs() < 1e-12, "{top}: {at:?}");
            assert_eq!(left(top, BooleanOp::Subtract), None, "{top}");
        }
        for top in [4.0 - 1.9e-5, 4.0, 5.0] {
            assert_eq!(left(top, BooleanOp::Intersect), None, "{top}");
        }
    }

    /// solidcraft#31836: a first operand that comes back whole is refused where its corners stand
    /// clear of the second, not where they stand a hair outside it, up to twice a skin at the
    /// default tolerance (4e-5). A finer tolerance of its own, as a boolean gives operands whose
    /// walls lie a hair apart, doesn't bring that nearer.
    #[test]
    fn a_whole_first_operand_a_hair_past_the_second_is_let_through_at_any_tolerance() {
        all_fixes();
        let kept = |past: f64, tolerance: f64, op: BooleanOp| {
            let block = make_box([0.0; 3], [4.0; 3]).unwrap();
            // the second operand holds all of the block but its top `past`, or that alone
            let tool = match op {
                BooleanOp::Subtract => make_box([-1.0, -1.0, 4.0 - past], [6.0, 6.0, 2.0]),
                _ => make_box([-1.0, -1.0, -1.0], [6.0, 6.0, 5.0 - past]),
            }
            .unwrap();
            session::run("first_kept", |k| {
                let (mut a, b) = (block.lock(), tool.lock());
                a.set_tolerance(tolerance);
                for id in a.vertex_list().to_vec() {
                    a.vertex_mut(id)?.tolerance = tolerance;
                }
                let own = a.faces().ids().map(|f| f.index() + 1).max().unwrap();
                let w = Witnesses::of(k, &a, &b, op, Expect::SOLID)?;
                Ok(Some(w.first_kept(k, &a, own)?.is_some()))
            })
            .unwrap()
            .unwrap()
        };
        for op in [BooleanOp::Subtract, BooleanOp::Intersect] {
            for tolerance in [1e-5, 1.4e-6] {
                for (past, refused) in [(1.2e-5, false), (3e-5, false), (1e-4, true), (1.0, true)] {
                    let found = kept(past, tolerance, op);
                    assert_eq!(found, refused, "{op:?} {past:e} past at {tolerance:e}");
                }
            }
        }
    }

    /// solidcraft#37439: two posts on a plate and a bar through both. A result made with a bar that
    /// stops short of the second post lacks a piece, though the first post's is there; the right one
    /// lacks none.
    #[test]
    fn a_result_that_lacks_one_of_two_pieces_is_told_from_the_right_one() {
        all_fixes();
        let posts = || {
            let plate = make_box([0.0; 3], [10.0, 4.0, 2.0]).unwrap();
            [1.0, 7.0].into_iter().fold(plate, |part, x| {
                let post = make_box([x, 1.0, 2.0], [2.0, 2.0, 5.0]).unwrap();
                boolean(part, post, BooleanOp::Union).unwrap().unwrap()
            })
        };
        let bar = |length: f64| make_box([0.5, 0.5, 4.0], [length, 3.0, 1.0]).unwrap();
        for op in [BooleanOp::Subtract, BooleanOp::Intersect, BooleanOp::Union] {
            for (length, whole) in [(9.0, true), (4.0, false)] {
                let result = boolean(posts(), bar(length), op).unwrap().unwrap();
                let (part, tool) = (posts(), bar(9.0));
                let has = session::run("has_every_piece", |k| {
                    let (r, a, b) = (result.lock(), part.lock(), tool.lock());
                    Ok(Some(has_every_piece(k, &r, &a, &b, op)?))
                });
                assert_eq!(has.unwrap(), Some(whole), "{op:?}, a bar of {length}");
            }
        }
    }

    /// solidcraft#39711: a slot cut across a block. A result whose slot is too shallow lacks a
    /// piece of the slot's wall, also when the three bodies are turned; the right one lacks none.
    #[test]
    fn a_piece_missing_from_a_result_is_missing_when_it_is_turned() {
        all_fixes();
        let block = || make_box([0.0; 3], [10.0, 4.0, 4.0]).unwrap();
        let slot = |low: f64| make_box([3.0, -1.0, low], [2.0, 6.0, 5.0]).unwrap();
        for (low, whole) in [(1.0, true), (3.0, false)] {
            let result = boolean(block(), slot(low), BooleanOp::Subtract);
            let result = result.unwrap().unwrap();
            let (part, tool) = (block(), slot(1.0));
            let has = session::run("lacks_no_piece_either_way", |k| {
                let (r, a, b) = (result.lock(), part.lock(), tool.lock());
                let op = BooleanOp::Subtract;
                let skin = skin_of(k, &a, &b);
                Ok(Some(lacks_no_piece_either_way(
                    k,
                    (Some(&r), false),
                    &a,
                    &b,
                    op,
                    skin,
                )?))
            });
            assert_eq!(has.unwrap(), Some(whole), "a slot down to {low}");
        }
    }

    /// solidcraft#28340: an empty-result witness vertex carries its own 3D zone tolerance.
    /// A vertex whose position lies inside the other operand only within its vertex tolerance
    /// (e.g. a coarse imported corner against a fine analytic cylinder) sits on the boundary
    /// and does not refute `Done::Empty`; a vertex past its vertex tolerance still refutes.
    #[test]
    fn empty_witness_respects_vertex_tolerance_and_refutes_past_it() {
        all_fixes();
        let make_shifted_box = |x_shift: f64, vertex_tol: f64| {
            let b = make_box([1.0, 0.0, 0.0], [1.0, 1.0, 1.0]).unwrap();
            {
                let mut g = b.lock();
                let mut shifted = 0usize;
                let ids: Vec<_> = g.vertex_list().to_vec();
                for vid in ids {
                    let v = g.vertex_mut(vid).unwrap();
                    if (v.point.x - 1.0).abs() < 1e-9 {
                        v.point.x -= x_shift;
                        v.tolerance = vertex_tol;
                        shifted += 1;
                    }
                }
                assert_eq!(shifted, 4);
            }
            b
        };
        let tool = make_box([0.0, -0.5, -0.5], [1.0, 2.0, 2.0]).unwrap();

        // Within vertex tolerance (0.001 mm <= 0.002 mm): on boundary, so empty is not refuted.
        let within = make_shifted_box(0.001, 0.002);
        let outcome = session::run("witness_within", |k| {
            let a = within.lock();
            let b = tool.lock();
            let w = Witnesses::of(k, &a, &b, BooleanOp::Intersect, Expect::SOLID)?;
            Ok(Some(matches!(w.refute(k), Done::Empty)))
        })
        .unwrap()
        .unwrap();
        assert!(outcome, "vertex within its tolerance must not refute empty");

        // Past vertex tolerance (0.005 mm > 0.002 mm): strictly inside, so empty IS refuted.
        let past = make_shifted_box(0.005, 0.002);
        let refuted = session::run("witness_past", |k| {
            let a = past.lock();
            let b = tool.lock();
            let w = Witnesses::of(k, &a, &b, BooleanOp::Intersect, Expect::SOLID)?;
            Ok(Some(matches!(
                w.refute(k),
                Done::Refused(Error::EmptyRefuted { .. })
            )))
        })
        .unwrap()
        .unwrap();
        assert!(refuted, "vertex past its tolerance must still refute empty");

        // Same rule for Subtract (void side of the tool): a coarse vertex sticking out of
        // the tool within its own vertex tolerance does not refute empty, while one past
        // its vertex tolerance still refutes.
        let make_outer_shifted = |x_shift: f64, vertex_tol: f64| {
            let b = make_box([0.0, 0.0, 0.0], [1.0, 1.0, 1.0]).unwrap();
            {
                let mut g = b.lock();
                let ids: Vec<_> = g.vertex_list().to_vec();
                for vid in ids {
                    let v = g.vertex_mut(vid).unwrap();
                    if (v.point.x - 1.0).abs() < 1e-9 {
                        v.point.x += x_shift;
                        v.tolerance = vertex_tol;
                    }
                }
            }
            b
        };
        let sub_within = make_outer_shifted(0.001, 0.002);
        let sub_ok = session::run("witness_sub_within", |k| {
            let a = sub_within.lock();
            let b = tool.lock();
            let w = Witnesses::of(k, &a, &b, BooleanOp::Subtract, Expect::SOLID)?;
            Ok(Some(matches!(w.refute(k), Done::Empty)))
        })
        .unwrap()
        .unwrap();
        assert!(
            sub_ok,
            "subtract witness within vertex tolerance must not refute empty"
        );
        let sub_past = make_outer_shifted(0.005, 0.002);
        let sub_refuted_at = session::run("witness_sub_past", |k| {
            let a = sub_past.lock();
            let b = tool.lock();
            let w = Witnesses::of(k, &a, &b, BooleanOp::Subtract, Expect::SOLID)?;
            Ok(Some(match w.refute(k) {
                Done::Refused(Error::EmptyRefuted { at }) => Some(at),
                _ => None,
            }))
        })
        .unwrap()
        .unwrap();
        let at = sub_refuted_at.expect("subtract witness past vertex tolerance must refute empty");
        assert_eq!(
            sub_past.classify_point(at).unwrap(),
            crate::PointClass::OnBoundary
        );
        assert_eq!(tool.classify_point(at).unwrap(), crate::PointClass::Outside);
    }

    /// #38320: a round bar beside a block's face, its seam `past` outside it, against a union that
    /// is the block alone. In a whole block only the skin is missing, and the union stands up to
    /// 3e-5; a bar 0.03 out is lost. Across a slot that is not at the bar's middle, the bar's piece
    /// in the slot is lost however thin the skin, though the middle of every edge of the bar lies
    /// in the block.
    #[test]
    fn a_union_that_drops_a_bar_stands_only_where_a_skin_is_all_it_lost() {
        all_fixes();
        let block = || make_box([0.0; 3], [5.0, 12.0, 40.0]).unwrap();
        let slot = make_box([3.0, -1.0, 14.85], [3.0, 14.0, 2.68]).unwrap();
        let narrow = make_box([3.0, -1.0, 9.2], [3.0, 14.0, 0.05]).unwrap();
        let cut = |tool: Body| {
            boolean(block(), tool, BooleanOp::Subtract)
                .unwrap()
                .unwrap()
        };
        let slotted = cut(slot);
        let narrowly = cut(narrow);
        for (name, union, past, stands) in [
            ("whole", &block(), 2e-5, true),
            ("whole", &block(), 2.5e-5, true),
            ("whole", &block(), 3e-2, false),
            ("slotted", &slotted, 2e-5, false),
            ("slotted", &slotted, 2.5e-5, false),
            ("narrowly slotted", &narrowly, 2.5e-5, false),
        ] {
            let bar = make_cylinder([4.0 + past, 6.0, 1.0], 1.0, 38.0).unwrap();
            let kept = session::run("held", |k| {
                let (a, b) = (union.lock(), bar.lock());
                let held = Held::of(k, &[&a, &b], Expect::SOLID)?;
                let result = brep_copy(k, &a)?;
                let done = held.refute(k, Done::Body(Box::new(result), None))?;
                Ok(Some(matches!(done, Done::Body(..))))
            })
            .unwrap()
            .unwrap();
            assert_eq!(kept, stands, "{name}, {past} past");
        }
    }
}
