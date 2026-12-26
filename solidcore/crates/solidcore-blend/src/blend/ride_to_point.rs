//! (not upstream) A concave round whose edge ends where a face beside it closes to a point, the
//! face's other edge there running tangentially into the round's own (#16948): a hub's foot on an
//! arm whose flank runs tangentially into the hub.
//!
//! Near that point V the face F is narrower than any round, so no ball rolls on it up to V, and
//! the round was refused at every radius. A ball fits all the same: where the contact line on F
//! reaches F's sharp convex edge E, the ball goes on riding E (edge contact,
//! `docs/generic-blend.md` §3.4), its other contact on the round's other face W. E and the round's
//! edge meet at V along one tangent, so there both contacts are V: the ball's section shrinks to
//! nothing and the round ends in the point V, as a round between faces that turn tangent does
//! (the corner that runs out, [`crate::blend::blend_corner::BlendEnd::RunsOut`]).
//!
//! The ride starts at the ball that touches F, E and W at once. It is found before the session,
//! and the round's edge is split there ([`split_at_rides`]: a vertex on the
//! edge, no geometry changed), as an edge is split where the contact crosses a tangent seam
//! ([`crate::blend::contact_crossings`]). The piece up to there rolls on F; the piece from there
//! to V is rolled onto E's pipe before its trace (`session/tangent_rollover.rs`), and the two
//! meet on the section of that one ball, the Join of §3.2.
//!
//! | Rust                      | What                                                         |
//! |---------------------------|--------------------------------------------------------------|
//! | [`may_ride_to_a_point`]   | whether an end of a round's edges may be such a point        |
//! | [`split_at_rides`]        | the edges split where the rides start, and the pieces        |
//!
//! Deviations: none of upstream's; no recursion.

use std::collections::BTreeMap;

use crate::blend::contact_crossings::{foot_on, split_edge_at};
use crate::blend::edge_support::pipe_foot;
use crate::blend::fillet_solver::p1::{test_manifold_tangent_rollover, FilletSolver};
use crate::blend::fillet_solver::p5::{edge_bounds_material, is_concave_edge};
use crate::error::{Result, SolidError};
use crate::geom::global_solver::SolverOperation;
use crate::geom::tol::ANG_TOL_RAD;
use crate::kernel::Kernel;
use crate::math::{det, Point2, Point3, Vec3, BIG_DOUBLE};
use crate::topology::{edge, vertex, Brep, EdgeId, FaceId, VertexId};

/// Stations along E, from V, at which the ball is placed before the ride's start is bisected.
const STATIONS: u32 = 64;

/// Halvings of the station interval that holds the ride's start.
const BISECTIONS: u32 = 60;

/// A piece of a round's edge whose ball rides an edge up to the point where the face beside it
/// closes. Made by [`split_at_rides`] only, on the body the pieces are of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PointRide {
    /// The piece.
    pub(crate) edge: EdgeId,
    /// F, the face beside the piece that closes to the point.
    pub(crate) face: FaceId,
    /// E, the edge of `face` the ball rides.
    pub(crate) side: EdgeId,
    /// V, where the piece ends in the point; `None` for a piece ridden whole that ends before it.
    pub(crate) point: Option<VertexId>,
}

/// A round's edges split where its rides start ([`split_at_rides`]).
#[derive(Debug, Clone)]
pub struct RideSplit {
    /// Each edge's pieces, in the order of its parameter (the edge alone where it is not split).
    pub pieces: Vec<Vec<EdgeId>>,
    /// The pieces that ride (`FilletSession::set_point_rides`).
    pub rides: Vec<PointRide>,
}

/// Whether `solver`'s round rides an edge up to `vertex` and fades out there
/// ([`FilletSolver::point_ride`]).
#[must_use]
pub(crate) fn fades_out_at(solver: &FilletSolver, vertex: VertexId) -> bool {
    solver.point_ride.is_some_and(|r| r.point == Some(vertex))
}

/// The side of `solver` that rides an edge up to a point ([`FilletSolver::point_ride`]), `None`
/// for any other round.
#[must_use]
pub(crate) fn riding_side(solver: &FilletSolver) -> Option<usize> {
    solver.point_ride?;
    solver.rolled_edges.iter().position(Option::is_some)
}

/// The parameters on the riding side `rail` of `solver` ([`riding_side`]) of the ball whose
/// contact with the other side is at `held` there. The riding side's support is the edge's pipe
/// moved in onto the edge, whose every angle at a section is one point: its parameters are the
/// foot on the pipe of the ball's centre ([`pipe_foot`]), not of the contact. `None` where the
/// centre has no foot on it.
///
/// # Errors
/// `SM_ERR_NULL_POINTER` without an offset surface; those of the evaluation and the drop.
pub(crate) fn riding_foot(
    k: &Kernel,
    solver: &FilletSolver,
    rail: usize,
    held: Point2,
) -> Result<Option<Point2>> {
    let slot = |ii: usize| {
        solver.surface(ii)?.ok_or_else(|| {
            SolidError::blend_null_defect(
                "blend::ride_to_point::riding_foot",
                "a round's solver has no offset surface on a side: the solver is set up with one \
                 on each side",
            )
        })
    };
    let centre = slot(usize::from(rail == 0))?
        .surface
        .surface
        .evaluate_point(k, held)?;
    let support = slot(rail)?.surface.base_surface();
    let domain = support.natural_uv_domain_with_nurb(k)?;
    pipe_foot(k, support, &domain, centre)
}

/// The part of a round's edge its ball rides on ([`rides`]).
#[derive(Debug, Clone, Copy)]
struct Ridden {
    /// The edge's place among the round's edges.
    index: usize,
    /// The part's bounds in the edge's parameter.
    from: f64,
    to: f64,
    face: FaceId,
    side: EdgeId,
    point: Option<VertexId>,
}

/// The places among `edges` of those that end at each vertex.
///
/// # Errors
/// Those of the topology queries.
fn edges_at_ends(b: &Brep, edges: &[EdgeId]) -> Result<BTreeMap<VertexId, Vec<usize>>> {
    let mut at: BTreeMap<VertexId, Vec<usize>> = BTreeMap::new();
    for (index, &e) in edges.iter().enumerate() {
        for v in edge::vertices(b, e, None)?.into_iter().flatten() {
            at.entry(v).or_default().push(index);
        }
    }
    Ok(at)
}

/// `e`'s unit tangent at its end `v`, away from it; `None` for a closed edge, or one with no
/// tangent there.
///
/// # Errors
/// Those of the topology queries.
fn away_from(k: &Kernel, b: &Brep, e: EdgeId, v: VertexId) -> Result<Option<Vec3>> {
    let (start, end) = (edge::start_vertex(b, e)?, edge::end_vertex(b, e)?);
    if start == end || (start != Some(v) && end != Some(v)) {
        return Ok(None);
    }
    let at_start = start == Some(v);
    let Ok(tangent) = edge::end_tangent(k, b, e, at_start).and_then(Vec3::unitize) else {
        return Ok(None);
    };
    Ok(Some(if at_start { tangent } else { -tangent }))
}

/// The edges that leave `v`, an end of `e`, along `e` within the kernel's angle tolerance, each
/// between a face of `e` and one other, and none of the round's own `edges`; with that face of
/// `e`, which has no width at `v`. Reads the body, and changes nothing on it.
///
/// # Errors
/// Those of the topology queries.
fn edges_along(
    k: &Kernel,
    b: &Brep,
    e: EdgeId,
    v: VertexId,
    edges: &[EdgeId],
) -> Result<Vec<(FaceId, EdgeId)>> {
    let Some(along) = away_from(k, b, e, v)? else {
        return Ok(Vec::new());
    };
    let faces = edge::faces(b, e, None)?;
    let mut out = Vec::new();
    for side in vertex::edges(b, v, None)? {
        let beside = edge::faces(b, side, None)?;
        let (2, Some(&face)) = (beside.len(), beside.iter().find(|f| faces.contains(f))) else {
            continue;
        };
        let Some(leaves) = away_from(k, b, side, v)? else {
            continue;
        };
        if leaves.dot(along) > det::cos(ANG_TOL_RAD) && !edges.contains(&side) {
            out.push((face, side));
        }
    }
    Ok(out)
}

/// The point `s` of the way along edge `side` from its end `v`; `None` without a curve.
///
/// # Errors
/// Those of the topology queries and the evaluation.
fn station(k: &Kernel, b: &Brep, side: EdgeId, v: VertexId, s: f64) -> Result<Option<Point3>> {
    let Some(curve) = edge::evaluation_curve(b, side)? else {
        return Ok(None);
    };
    let from_start = edge::start_vertex(b, side)? == Some(v);
    let t = edge::interval(b, side)?.evaluate(if from_start { s } else { 1.0 - s });
    Ok(Some(curve.evaluate_point(k, t)?))
}

/// Whether `side`, an edge of the face beside a round, leaves its end `v` outside `wall`, the
/// round's other face: so it does where the round's edge is concave, and where that is convex it
/// lies behind `wall`, and no ball on it ever comes clear of `wall`. Read at the first of the
/// [`STATIONS`], since at `v` the two touch.
///
/// # Errors
/// Those of the topology queries, the evaluations and the drop.
fn leaves_outside(k: &Kernel, b: &Brep, wall: FaceId, side: EdgeId, v: VertexId) -> Result<bool> {
    let Some(on) = station(k, b, side, v, 1.0 / f64::from(STATIONS))? else {
        return Ok(false);
    };
    Ok(foot_on(k, b, wall, on)?.is_some_and(|((foot, _), out)| (on - foot).dot(out) > 0.0))
}

/// Whether a round along `edges`, at the matching `radii`, may ride an edge up to a point at an
/// end of theirs that no other of them shares: whether an edge of a face beside the round leaves
/// that end along it and outside the round's other face, and a ball that rests on the face there
/// is found clear of that other face further along ([`ride_start`]). Whether that edge is sharp and
/// convex, and the ride's place on the round's edges, is [`split_at_rides`]'s to say. Reads the body
/// only, so a caller may ask it before a blend that must come out as without it.
///
/// # Errors
/// Those of the topology queries, the evaluations and the drops; a cancellation.
pub fn may_ride_to_a_point(k: &Kernel, b: &Brep, edges: &[EdgeId], radii: &[f64]) -> Result<bool> {
    for (&v, at) in &edges_at_ends(b, edges)? {
        k.check_cancelled("blend::ride_to_point::may_ride_to_a_point")?;
        let &[index] = at.as_slice() else {
            continue;
        };
        let (Some(&e), Some(&radius)) = (edges.get(index), radii.get(index)) else {
            continue;
        };
        let faces = edge::faces(b, e, None)?;
        for (face, side) in edges_along(k, b, e, v, edges)? {
            let Some(&wall) = faces.iter().find(|&&f| f != face) else {
                continue;
            };
            if leaves_outside(k, b, wall, side, v)?
                && ride_start(k, b, [face, wall], side, v, radius)?.is_some()
            {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

/// Whether `e` is concave on its material side, between two faces: an edge a round fills.
///
/// # Errors
/// Those of the topology queries and of the convexity test.
fn fills(k: &Kernel, b: &mut Brep, e: EdgeId) -> Result<bool> {
    Ok(edge::faces(b, e, None)?.len() == 2
        && edge_bounds_material(b, e)?
        && is_concave_edge(k, b, e)?)
}

/// The face beside `e` that closes to a point at its end `v`, and that face's other edge there
/// ([`edges_along`]): sharp and convex. `None` where there is none.
///
/// # Errors
/// Those of the topology queries and of the tangency and convexity tests.
fn closing_side(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    v: VertexId,
    edges: &[EdgeId],
) -> Result<Option<(FaceId, EdgeId)>> {
    for (face, side) in edges_along(k, b, e, v, edges)? {
        if edge_bounds_material(b, side)?
            && !is_concave_edge(k, b, side)?
            && !test_manifold_tangent_rollover(k, b, side, ANG_TOL_RAD)?.0
        {
            return Ok(Some((face, side)));
        }
    }
    Ok(None)
}

/// The centre of the ball of `radius` that touches `face` at its edge `side` and touches `wall`:
/// the first along `side` from its end `v` that [`STATIONS`] even stations tell apart. At `v` the
/// ball resting on `face` lies `radius` deep in `wall`, the edge being concave there; `None` where
/// it does not, where it is not clear of `wall` at any station along `side`, or where a contact
/// is not found or not finite.
///
/// A stretch between two stations where the ball is clear and then not again is not seen. The
/// round is then built with its ride begun too late or not at all, which the checks after the trace
/// refuse: the piece before the ride has to lie on `face`, and the ride's balls have to be held
/// by the edge.
///
/// # Errors
/// Those of the topology queries, the evaluations and the drops; a cancellation.
fn ride_start(
    k: &Kernel,
    b: &Brep,
    [face, wall]: [FaceId; 2],
    side: EdgeId,
    v: VertexId,
    radius: f64,
) -> Result<Option<Point3>> {
    let ball = |s: f64| -> Result<Option<(Point3, f64)>> {
        let Some(on) = station(k, b, side, v, s)? else {
            return Ok(None);
        };
        let Some((_, up)) = foot_on(k, b, face, on)? else {
            return Ok(None);
        };
        let centre = on + up * radius;
        let Some(((foot, _), out)) = foot_on(k, b, wall, centre)? else {
            return Ok(None);
        };
        Ok(Some((centre, (centre - foot).dot(out) - radius)))
    };
    // whether the ball at `s` is clear of the wall; `None` where that is not known
    let clear = |s: f64| -> Result<Option<bool>> {
        Ok(match ball(s)? {
            Some((_, gap)) if gap >= 0.0 => Some(true),
            Some((_, gap)) if gap < 0.0 => Some(false),
            _ => None,
        })
    };
    if clear(0.0)? != Some(false) {
        return Ok(None);
    }
    let mut lo = 0.0;
    for i in 1..=STATIONS {
        k.check_cancelled("blend::ride_to_point::ride_start")?;
        let mut hi = f64::from(i) / f64::from(STATIONS);
        match clear(hi)? {
            Some(true) => {}
            Some(false) => {
                lo = hi;
                continue;
            }
            None => return Ok(None),
        }
        for _ in 0..BISECTIONS {
            let mid = 0.5 * (lo + hi);
            match clear(mid)? {
                Some(true) => hi = mid,
                Some(false) => lo = mid,
                None => return Ok(None),
            }
        }
        return Ok(ball(hi)?.map(|(centre, _)| centre));
    }
    Ok(None)
}

/// Where the balls of a constant round along `edges`, at the matching `radii`, ride a sharp edge
/// up to a point where the face beside the round closes ([the module](self)): from each end of the
/// chain that is such a point, back along the chain to where the ball rests on that face again.
/// Empty where no end is one, `None` where a ride does not start within the chain, or runs over an
/// edge that is not concave between that face and one other, or that does not run on smoothly.
///
/// # Errors
/// Those of the topology queries, the tangency and convexity tests, the evaluations and the
/// drops; a cancellation.
fn rides(k: &Kernel, b: &mut Brep, edges: &[EdgeId], radii: &[f64]) -> Result<Option<Vec<Ridden>>> {
    let at_ends = edges_at_ends(b, edges)?;
    let mut plan: Vec<Ridden> = Vec::new();
    for (&v, at) in &at_ends {
        k.check_cancelled("blend::ride_to_point::rides")?;
        let &[index] = at.as_slice() else {
            continue;
        };
        let (Some(&e), Some(&radius)) = (edges.get(index), radii.get(index)) else {
            return Ok(None);
        };
        if !(radius.is_finite() && radius > 0.0) {
            return Ok(None);
        }
        let Some((face, side)) = closing_side(k, b, e, v, edges)? else {
            continue;
        };
        // a convex edge there is another round of the same call, with no ride
        if !fills(k, b, e)? {
            continue;
        }
        // back along the chain from V, each edge ridden whole until one holds the start
        let (mut index, mut near) = (index, v);
        loop {
            let Some(&piece) = edges.get(index) else {
                return Ok(None);
            };
            k.check_cancelled("blend::ride_to_point::rides")?;
            let faces = edge::faces(b, piece, None)?;
            let (true, Some(&wall)) = (faces.contains(&face), faces.iter().find(|&&f| f != face))
            else {
                return Ok(None);
            };
            if !fills(k, b, piece)? {
                return Ok(None);
            }
            let Some(centre) = ride_start(k, b, [face, wall], side, v, radius)? else {
                return Ok(None);
            };
            let Some(curve) = edge::evaluation_curve(b, piece)? else {
                return Ok(None);
            };
            let ivl = edge::interval(b, piece)?;
            let on = curve.drop_point(
                k,
                &ivl,
                centre,
                None,
                BIG_DOUBLE,
                None,
                SolverOperation::Minimize,
            )?;
            if !on.success {
                return Ok(None);
            }
            let near_start = edge::start_vertex(b, piece)? == Some(near);
            let far_end = if near_start { ivl.max() } else { ivl.min() };
            let far = if near_start {
                edge::end_vertex(b, piece)?
            } else {
                edge::start_vertex(b, piece)?
            };
            // a start within the tolerance of the far end is that end's own section
            let at = curve.evaluate_point(k, on.parameter)?;
            let whole = at.distance(curve.evaluate_point(k, far_end)?)
                <= 2.0 * edge::tolerance(b, piece)?.max(b.tolerance());
            let start = if whole { far_end } else { on.parameter };
            let (from, to) = if near_start {
                (ivl.min(), start)
            } else {
                (start, ivl.max())
            };
            // the chain's two ends ride the same stretch: no ball rests on the face between
            if plan
                .iter()
                .any(|r| r.index == index && r.from < to && from < r.to)
            {
                return Ok(None);
            }
            plan.push(Ridden {
                index,
                from,
                to,
                face,
                side,
                point: (near == v).then_some(v),
            });
            if !whole {
                break;
            }
            let Some(far) = far else {
                return Ok(None);
            };
            let next = match at_ends.get(&far).map(Vec::as_slice) {
                Some(&[one, other]) if one == index => other,
                Some(&[one, other]) if other == index => one,
                _ => return Ok(None),
            };
            if radii
                .get(next)
                .is_none_or(|r| r.to_bits() != radius.to_bits())
            {
                return Ok(None);
            }
            let on = match edges.get(next) {
                Some(&on) => (away_from(k, b, piece, far)?, away_from(k, b, on, far)?),
                None => (None, None),
            };
            let (Some(back), Some(ahead)) = on else {
                return Ok(None);
            };
            if ahead.dot(-back) <= det::cos(ANG_TOL_RAD) {
                return Ok(None);
            }
            (index, near) = (next, far);
        }
    }
    Ok(Some(plan))
}

/// `edges` split where the rides of a constant round along them, at the matching `radii`, start
/// ([`rides`]): the pieces, and those of them that ride. `None`, the body as it was, where none
/// rides, a ride is not found, or the editor makes no vertex where one starts.
///
/// # Errors
/// Those of the search ([`rides`]), of the split and of the topology queries.
pub fn split_at_rides(
    k: &mut Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    radii: &[f64],
) -> Result<Option<RideSplit>> {
    if edges.len() != radii.len() {
        return Ok(None);
    }
    let Some(plan) = rides(k, b, edges, radii)?.filter(|plan| !plan.is_empty()) else {
        return Ok(None);
    };
    let mut split = RideSplit {
        pieces: Vec::new(),
        rides: Vec::new(),
    };
    for (index, &e) in edges.iter().enumerate() {
        k.check_cancelled("blend::ride_to_point::split_at_rides")?;
        let ridden: Vec<&Ridden> = plan.iter().filter(|r| r.index == index).collect();
        let ivl = edge::interval(b, e)?;
        let mut at: Vec<f64> = ridden
            .iter()
            .flat_map(|r| [r.from, r.to])
            .filter(|&t| ivl.min() < t && t < ivl.max())
            .collect();
        at.sort_by(f64::total_cmp);
        at.dedup();
        let pieces = split_edge_at(k, b, e, &at)?;
        if pieces.len() != at.len().saturating_add(1) {
            return Ok(None);
        }
        for r in ridden {
            // the piece that fills the ridden part
            let mut found = None;
            for &piece in &pieces {
                let middle = edge::interval(b, piece)?.evaluate(0.5);
                if r.from < middle && middle < r.to {
                    found = Some(piece);
                }
            }
            let Some(edge) = found else {
                return Ok(None);
            };
            split.rides.push(PointRide {
                edge,
                face: r.face,
                side: r.side,
                point: r.point,
            });
        }
        split.pieces.push(pieces);
    }
    Ok(Some(split))
}
