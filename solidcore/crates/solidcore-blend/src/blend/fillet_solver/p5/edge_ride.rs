//! A concave round's rail that leaves its face partway across a sharp convex edge rides that
//! edge (not upstream; solidcore-native, #16948): the ball touches the edge between the two
//! points where its rail meets it, its centre on the pipe of its radius about the edge, as a
//! round wider than its face does all along (`fillet_executive/session/tangent_rollover.rs`,
//! generic-blend.md §3.4, edge contact).
//!
//! The ride is the construction where no wall carried on trims the round: the edge's other
//! face is not a plane, nor an analytic cylinder or cone that continues as itself
//! ([`ContinuedWall::of`]), whose crease with the round the keep-surface overflow trims at
//! (`rails_fit.rs`, `concave_blend_walls_past`). The rails' judgement takes a run off the face
//! between the edge's ends that leaves and comes back across the same such edge as ridden, not
//! as an overflow; the rollover recovery after it puts the ball of the run's piece on the edge's
//! pipe (`recovery.rs`, `rides_run`, `ride_end`) and checks nine balls of it against the faces'
//! fan after the trace (`ride_carried`).
//!
//! A round rides only where its caller asks (`FilletSession::set_ride_edges`): the caller builds
//! it so after the round was refused, so a round that builds another way keeps its result. The
//! refused session says whether a rail could have ridden (`FilletSession::left_an_edge_ride`).
//! A ride that fails is refused as the run was: the ops blend builds the blend again without it.
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`edge_ride`], [`EdgeRide`], [`ride_beyond`], [`balls_held_by_edge`] | none |
//!
//! Deviations: none of upstream's; there is no recursion.

use super::rails_fit::{edge_bounds_material, is_concave_edge};
use super::FilletSolverOps;
use crate::blend::edge_support::{
    edge_pipe_between, held_by_edge, outward_normal_near, void_edgeuse, EdgeSupport, FanReach,
};
use crate::blend::fillet_overflow::ContinuedWall;
use crate::blend::fillet_solver::p1::test_manifold_tangent_rollover;
use crate::blend::fillet_standard_solver::p1::FilletSurfaceGeneratorType;
use crate::curve::curve::Curve;
use crate::error::Result;
use crate::geom::extent1d::Extent1d;
use crate::kernel::Kernel;
use crate::topology::{edge, edgeuse::p1 as eu, Brep, EdgeId, FaceId};

/// The support a rail rides an edge on, and the face beyond the edge.
pub(in crate::blend::fillet_solver) struct EdgeRide {
    /// The edge's pipe, moved in by the ball's radius ([`edge_pipe_between`]), over the fan
    /// between the faces' normals and past both ([`FanReach::PastNormals`]).
    pub support: EdgeSupport,
    /// The edge's other face, the one beyond it from the rail's face.
    pub beyond: FaceId,
}

/// The face beyond `side` from `face` where `solver`'s rail on `face` may ride `side`, leaving
/// `face` across it: for a constant round of circular section whose own edge is concave (it adds
/// material), across a side edge that bounds material, is convex and not tangent, between `face`
/// and one other face that does not carry on as a plane, cylinder or cone
/// ([`ContinuedWall::of`]). `None` otherwise. Whether the edge has a pipe the ball can roll on is
/// [`edge_ride`]'s.
///
/// # Errors
/// Those of the topology queries, the convexity and tangency tests and the wall's reading.
pub(in crate::blend::fillet_solver) fn ride_beyond(
    solver: &dyn FilletSolverOps,
    k: &Kernel,
    target: &mut Brep,
    face: FaceId,
    side: EdgeId,
) -> Result<Option<FaceId>> {
    let base = solver.solver();
    let circular = base
        .fsg
        .as_ref()
        .is_some_and(|g| g.fillet_surface_generator_type() == FilletSurfaceGeneratorType::Circular);
    if !circular || solver.constant_radii().is_none() {
        return Ok(None);
    }
    let Some(own) = base.edgeuse(0)? else {
        return Ok(None);
    };
    let Some(own) = eu::edge(target, own)? else {
        return Ok(None);
    };
    if side == own
        || !edge_bounds_material(target, own)?
        || !is_concave_edge(k, target, own)?
        || !edge_bounds_material(target, side)?
        || is_concave_edge(k, target, side)?
    {
        return Ok(None);
    }
    let (tangent, _) = test_manifold_tangent_rollover(k, target, side, base.tangency_tolerance)?;
    if tangent {
        return Ok(None);
    }
    let beyond = match edge::faces(target, side, None)?.as_slice() {
        [a, b] if *a == face && *b != face => *b,
        [a, b] if *b == face && *a != face => *a,
        _ => return Ok(None),
    };
    Ok(ContinuedWall::of(k, target, beyond)?
        .is_none()
        .then_some(beyond))
}

/// What `solver`'s rail `which`, on `face`, rides where it leaves `face` across `side`
/// ([`ride_beyond`]): the pipe about `side` from `face` to its face beyond. `None` where it rides
/// nothing there, or the edge has no pipe ([`edge_pipe_between`]).
///
/// # Errors
/// Those of [`ride_beyond`] and of the pipe's construction.
pub(in crate::blend::fillet_solver) fn edge_ride(
    solver: &dyn FilletSolverOps,
    k: &Kernel,
    target: &mut Brep,
    face: FaceId,
    side: EdgeId,
    which: usize,
) -> Result<Option<EdgeRide>> {
    let Some(beyond) = ride_beyond(solver, k, target, face, side)? else {
        return Ok(None);
    };
    let Some(slot) = solver.solver().surface(which)? else {
        return Ok(None);
    };
    let radius = slot.surface.offset_distance().abs();
    let Some(proved_at) = void_edgeuse(target, side, face)? else {
        return Ok(None);
    };
    let support = edge_pipe_between(
        k,
        target,
        side,
        [face, beyond],
        radius,
        proved_at,
        FanReach::PastNormals,
    )?;
    Ok(support.map(|support| EdgeRide { support, beyond }))
}

/// The points inside a riding piece's other rail its balls are checked at, less one.
const RIDE_CHECKS: u32 = 10;

/// Whether the balls of `radius` whose contacts with `face` run along `rail` (its curve and
/// span) ride `side`, the sharp convex edge between `sides`. Checked at nine points spread evenly
/// inside the span ([`RIDE_CHECKS`]), not between them: the ball's centre, `radius` from the
/// contact along `face`'s outward normal, lies `radius` from `side` (within `fit` and twice the
/// edge's tolerance, the bound a rail rolled onto an edge is accepted on), and the ball lies in the
/// closed fan between the outward normals of `sides` at that point of the edge, to within the
/// same bound its centre is known to ([`held_by_edge`]). The pipe's fan is taken at the edge's
/// middle; this looks at it where the ball is.
///
/// # Errors
/// Those of the evaluations, the drops, the normals and the closest points; a cancellation.
#[allow(clippy::too_many_arguments)]
pub(in crate::blend) fn balls_held_by_edge(
    k: &Kernel,
    target: &Brep,
    (rail, span): (&Curve, Extent1d),
    face: FaceId,
    radius: f64,
    fit: f64,
    side: EdgeId,
    sides: [FaceId; 2],
) -> Result<bool> {
    let zone = edge::tolerance(target, side)?.max(target.tolerance());
    let bound = fit + 2.0 * zone;
    for i in 1..RIDE_CHECKS {
        k.check_cancelled("blend::fillet_solver::p5::edge_ride::balls_held_by_edge")?;
        let at = span.evaluate(f64::from(i) / f64::from(RIDE_CHECKS));
        let foot = rail.evaluate_point(k, at)?;
        let Some(up) = outward_normal_near(k, target, face, foot)? else {
            return Ok(false);
        };
        let centre = foot + up * radius;
        let on = crate::query::api_queries::edge_closest_point(k, target, side, centre)?.closest;
        if (on.distance - radius).abs() > bound {
            return Ok(false);
        }
        let [n0, n1] = sides;
        let (Some(n0), Some(n1)) = (
            outward_normal_near(k, target, n0, on.point)?,
            outward_normal_near(k, target, n1, on.point)?,
        ) else {
            return Ok(false);
        };
        if !held_by_edge(centre, on.point, n0, n1, bound)? {
            return Ok(false);
        }
    }
    Ok(true)
}
