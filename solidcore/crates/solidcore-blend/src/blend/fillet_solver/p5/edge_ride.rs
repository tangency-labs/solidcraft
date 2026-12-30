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
//! A face that narrows to a point at an end of the edge gets too narrow for the ball before the
//! point (#42055). The run off it goes on to that end, and the ball rides the face's rim from
//! where the rail meets it to the point ([`narrows_to_a_point`]), whatever the face beyond is: the
//! ball's contacts on the two faces meet at the point, so the round runs out there and no wall
//! trims it (`recovery.rs`, `ride_out`).
//!
//! A round rides only where its caller asks (`FilletSession::set_ride_edges`): the caller builds
//! it so after the round was refused, so a round that builds another way keeps its result. The
//! refused session says whether a rail could have ridden (`FilletSession::left_an_edge_ride`).
//! A run-out at a point is asked for on its own (`FilletSession::set_run_outs`), after a round
//! that rides partway or ends another way was refused too.
//! A ride that fails is refused as the run was: the ops blend builds the blend again without it.
//!
//! | Rust | Upstream |
//! |------|----------|
//! | [`edge_ride`], [`EdgeRide`], [`ride_beyond`], [`narrows_to_a_point`], [`balls_held_by_edge`] | none |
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
use crate::math::{Vec3, EFF_ZERO};
use crate::topology::{edge, edgeuse::p1 as eu, Brep, EdgeId, FaceId, VertexId};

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
/// ([`ContinuedWall::of`]), or whatever that face is where the ride goes on to the vertex `to` and
/// `face` narrows to a point there ([`narrows_to_a_point`]). `None` otherwise. Whether the edge has
/// a pipe the ball can roll on is [`edge_ride`]'s.
///
/// # Errors
/// Those of the topology queries, the convexity and tangency tests and the wall's reading.
pub(in crate::blend::fillet_solver) fn ride_beyond(
    solver: &dyn FilletSolverOps,
    k: &Kernel,
    target: &mut Brep,
    face: FaceId,
    side: EdgeId,
    to: Option<VertexId>,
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
    // (#42055) where the face narrows to a point between the two, the round runs out there and
    // rolls onto nothing beyond
    if let Some(at) = to {
        let tangency = solver.solver().tangency_tolerance;
        return Ok(narrows_to_a_point(tangency, k, target, [own, side], at)?.then_some(beyond));
    }
    Ok(ContinuedWall::of(k, target, beyond)?
        .is_none()
        .then_some(beyond))
}

/// Not upstream (#42055): whether edges `own` and `side` leave the vertex `at` along one tangent, to
/// the angle `tangency`, so the face between them narrows to a point there. Not where
/// one of them does not end at `at`.
///
/// # Errors
/// Those of the edges' vertices, curves and evaluations.
pub(super) fn narrows_to_a_point(
    tangency: f64,
    k: &Kernel,
    target: &Brep,
    [own, side]: [EdgeId; 2],
    at: VertexId,
) -> Result<bool> {
    // the tangents leaving the vertex, at each end of an edge there
    let leaving = |e: EdgeId| -> Result<Vec<Vec3>> {
        let Some(curve) = edge::curve(target, e)? else {
            return Ok(Vec::new());
        };
        let ivl = edge::interval(target, e)?;
        let (start, end) = edge::start_end_vertices(target, e)?;
        let mut out = Vec::new();
        for (vertex, t, sense) in [(start, ivl.min(), 1.0), (end, ivl.max(), -1.0)] {
            if vertex != Some(at) {
                continue;
            }
            // on the edge's own side of its end: its curve may run on and turn at a knot there
            // (`true` is the piece starting at the knot). Where it has no speed, the direction
            // it leaves in
            let values = curve.evaluate(k, t, 1, sense > 0.0, true)?;
            if let Some(&along) = values.get(1).filter(|v| v.length() > EFF_ZERO) {
                out.push(along * sense);
            }
        }
        Ok(out)
    };
    let beside = leaving(side)?;
    for along in leaving(own)? {
        for other in &beside {
            if along.angle_between(*other)? < tangency {
                return Ok(true);
            }
        }
    }
    Ok(false)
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
    to: Option<VertexId>,
) -> Result<Option<EdgeRide>> {
    let Some(beyond) = ride_beyond(solver, k, target, face, side, to)? else {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::curve::curve::Curve;
    use crate::geom::extent1d::Extent1d;
    use crate::math::Point3;
    use crate::nurbs::b_spline_curve::p1::{BSplineCurveForm, CanonicalData, KnotType};
    use crate::nurbs::b_spline_curve::BSplineCurve;
    use crate::nurbs::b_spline_surface_n_lib::p2::OrientType;
    use crate::topology::{Edgeuse, Vertexuse};

    /// The cubic B-spline curve of `points`, a Bezier piece on each unit from 0.
    fn cubics(points: &[Point3]) -> Curve {
        let pieces = (points.len() - 1) / 3;
        let knots: Vec<f64> = (0..=u32::try_from(pieces).unwrap())
            .map(f64::from)
            .collect();
        let mut knot_multiplicities = vec![3; pieces + 1];
        knot_multiplicities[0] = 4;
        knot_multiplicities[pieces] = 4;
        BSplineCurve::create_canonical(&CanonicalData {
            dim: 3,
            degree: 3,
            control_points: points,
            form: BSplineCurveForm::Unspecified,
            knot_multiplicities: &knot_multiplicities,
            knots: &knots,
            knot_type: KnotType::Unspecified,
            weights: None,
            trim: None,
        })
        .unwrap()
        .into()
    }

    /// Adds the edge from `at` to `far` on `curve` over `[from, from + 1]`, or from `far` to `at`
    /// with `back`, with a use each way: its ends are read there.
    fn edge_at(b: &mut Brep, at: VertexId, curve: Curve, from: f64, back: bool) -> EdgeId {
        let far = b.add_vertex(Vec3::new(2.0, 1.0, 0.0)).unwrap();
        let ends = if back { [far, at] } else { [at, far] };
        let e = b.add_edge(ends[0], ends[1]).unwrap();
        let uses = [(ends[0], OrientType::Same), (ends[1], OrientType::Opposite)].map(
            |(vertex, orientation)| {
                let start = b
                    .add_vertexuse_record(Vertexuse {
                        vertex: Some(vertex),
                        ..Vertexuse::default()
                    })
                    .unwrap();
                b.add_edgeuse_record(Edgeuse {
                    edge: Some(e),
                    vertexuse: Some(start),
                    orientation,
                    ..Edgeuse::default()
                })
                .unwrap()
            },
        );
        let edge = b.edge_mut(e).unwrap();
        edge.edgeuses.extend(uses);
        edge.curve = Some(curve);
        edge.interval = Extent1d::from_min_max(from, from + 1.0);
        e
    }

    /// Whether the face between a straight edge along X from the origin and one on the piece
    /// `side` from there narrows to a point there. Asked with each edge starting at the origin
    /// and ending there, and with `beyond`, the control points past the origin on the side's
    /// curve: every way gives one answer.
    fn narrows(side: [Vec3; 3], beyond: Option<[Vec3; 3]>) -> bool {
        let k = Kernel::default();
        let o = Point3::ZERO;
        let straight = [o, Vec3::X, Vec3::X * 2.0, Vec3::X * 3.0];
        let mut curve: Vec<Point3> = beyond
            .iter()
            .flat_map(|b| b.iter().rev().copied())
            .collect();
        curve.push(o);
        curve.extend(side);
        let start = if beyond.is_some() { 1.0 } else { 0.0 };
        let mut answers = Vec::new();
        for (own_back, side_back) in [(false, false), (false, true), (true, false), (true, true)] {
            let turned = |points: &[Point3], back: bool| {
                let mut points = points.to_vec();
                if back {
                    points.reverse();
                }
                cubics(&points)
            };
            let mut b = Brep::new();
            let at = b.add_vertex(o).unwrap();
            let own = edge_at(&mut b, at, turned(&straight, own_back), 0.0, own_back);
            // turned round, the side's piece comes first on its curve
            let from = if side_back { 0.0 } else { start };
            let side = edge_at(&mut b, at, turned(&curve, side_back), from, side_back);
            answers.push(narrows_to_a_point(0.017, &k, &b, [own, side], at).unwrap());
        }
        assert!(answers.iter().all(|a| *a == answers[0]), "{answers:?}");
        answers[0]
    }

    /// A Bezier curve whose first two control points are one has no speed there: it leaves
    /// towards the third (its second derivative is six times the way there).
    #[test]
    fn a_face_narrows_to_a_point_beside_an_edge_that_starts_without_speed() {
        let onto = |third: Vec3| [Vec3::ZERO, third, Vec3::new(2.0, 1.0, 0.0)];
        assert!(narrows(onto(Vec3::X), None));
        assert!(!narrows(onto(Vec3::Y), None));
    }

    /// The side's curve runs on past the point and turns a corner there: only the edge's own
    /// piece says which way the edge leaves.
    #[test]
    fn a_face_narrows_to_a_point_by_the_edge_s_own_piece_of_a_curve_with_a_corner() {
        let along = |d: Vec3| [d, d * 2.0, Vec3::new(2.0, 1.0, 0.0)];
        assert!(narrows(along(Vec3::X), Some(along(Vec3::Y))));
        assert!(!narrows(along(Vec3::Y), Some(along(Vec3::X))));
    }
}
