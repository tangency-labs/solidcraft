//! The plan of a constant round on edges of a flat face that run tangentially into the foot of a
//! taller wall standing on that face, where the contact line is still under the wall past the
//! edge that touches it: an event of the geometry, read before the executives run, for an
//! application that builds that round as this note says.
//!
//! An equal chamfer meets the same event and is planned the same way, its distance standing
//! for the radius: the walls and the sides are upright on the face, so its contact line too
//! lies that distance in from the edge (#15082).
//!
//! Not upstream (solidcore's; tangency-labs/solidcraft#29160). The executives build that end,
//! the tangent end (`docs/generic-blend.md` §3.1: the end curve built outward from the point
//! where the round touches the wall, never intersected into it), only within the blend of the
//! edge that touches the wall: each edge of a chain has its own solver, and only that one has
//! the end. Where the contact line is still under the wall at that edge's far end, the next
//! edge's contact line leaves its face into the wall's material and the blend is refused. The
//! round asked for is kept at its radius and trimmed along its crease with the wall carried on
//! downwards (§5: a feature standing in a round's band is kept, its walls carried down).
//!
//! With B the body, L the body less everything above the face the round rolls on, R what the
//! round takes off L, and P the wall's foot (B's section just above that face) carried down
//! through the round's band, the result is
//!
//! ```text
//! F = B - (R \ P)
//! ```
//!
//! Every boolean of that is transversal but at the touch points, where the round, the wall and
//! the face meet in one point with one tangent: there the crease has a node, and a boolean
//! through it traces a near kink the model check refuses (`Bad CurveCusp`, a 4.6e-5 knee on the
//! reduced case). So a small wedge about each touch point is left out of the booleans and built
//! by the executives instead, on a local model of the three surfaces that meet there, long
//! enough for the contact line to come out from under the wall within one edge: the piece of
//! that model's round inside the wedge is the piece of the result there. The wedge holds the
//! touch point: it starts a little behind it, along the wall, where the round is not, as a face
//! through the touch point would meet the round's tip at a grazing angle there; behind the
//! touch point the local model follows the body's own side, which may be another face than the
//! wall's ahead of it.
//!
//! [`plan`] decides whether the event holds and lays out the construction's tools:
//! - the face's level and normal, the slabs that cut the body about it and the move that
//!   carries the walls' foot down;
//! - each [tangent end](TangentEnd): the local model (below and above the face), its edge to
//!   round and the wedge;
//! - the edges the chain is [carried on](WallCarriedDown::carried_on) along: where the picked
//!   edges stop at a smooth vertex one edge short of a touch point and the face is narrower
//!   there than the radius, the round has nowhere to end before the touch point, and is carried
//!   on to it as a round on a plain face is carried on until it runs out.
//!
//! It applies to one radius and picked edges that all lie between one flat face and upright
//! faces (planes holding the face's normal, circular cylinders along it), with at least one
//! tangent end: an end of the chain where the picked edge and the foot edge of an upright wall
//! leave one vertex in one direction along the same flat face, the wall's side of the face
//! curving away from the edge's. The event is that at one such end the round's contact point
//! is off the face where the chain goes on past the wall or stops short of it: at the far end
//! of the edge that touches the wall, or at the end of the picks one edge short of the touch
//! point. Where the contact line comes out from under every wall within the edge that touches
//! it, the executives build the tangent end themselves.
//!
//! Anything else gets no plan, and the blend goes on as the executives build it.

use std::collections::{BTreeMap, BTreeSet};

use crate::blend::chamfer_side::outward;
use crate::blend::fillet_executive::session::fit_size::{support_of, Support};
use crate::error::Result;
use crate::geom::tol::{brep_zone_tol_3d, SmallTopoType};
use crate::kernel::Kernel;
use crate::math::det;
use crate::math::{Point3, Vec3};
use crate::query::api_queries::edge_closest_point;
use crate::query::brep::{calculate_bounding_box, BoundingBoxOptions};
use crate::query::face::p1::point_on_face;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::{edge, vertex, Brep, EdgeId, FaceId, VertexId};

/// The operation the plan's cancel polls name.
const OP: &str = "wall_carried_down";

/// How far a direction may lean off what the plan asks of it (square or parallel), in the
/// sine of the angle: the walls of a part drawn on a sketch and extruded agree to within
/// rounding, and three-point arcs come within 1e-5 rad of tangency.
const LEAN: f64 = 1e-4;

/// How far below the face the round rolls on the walls are carried down, as a share of the
/// radius: the round reaches one radius down an upright side face.
const DEPTH: f64 = 1.25;

/// How far past [`DEPTH`] a tool reaches, as a share of the radius, so no face of it lies on
/// the face the round rolls on.
const MARGIN: f64 = 0.25;

/// The local model's width inwards from its walls and its length behind the touch point, as a
/// share of the radius.
const WIDTH: f64 = 4.0;

/// The longest arc of a circular wall a local model follows, in radians.
const TURN: f64 = 1.5;

/// The wedge's length along the edge, as a share of the radius, where the edges allow it.
const WEDGE: f64 = 0.5;

/// How far behind the touch point, along the wall, a wedge starts, as a share of its length.
/// The round's tip touches the wall at the touch point, tangent to it, so a face of the wedge
/// through that point would be crossed by the round there at a grazing angle, and the booleans
/// that cut the wedge out and put its piece back would find crossings a few tolerances apart
/// along the wall's edge there (a 1e-12 change of the walls moves them, and the merge can fail).
/// Started behind it, the wedge holds the tip, and its faces cross the walls where the round
/// is not.
const LEAD: f64 = 0.5;

/// How far past its walls and its face's band a wedge reaches, as a share of the radius.
const PAST: f64 = 0.25;

/// How tall a local model is above and below the face, as a share of the radius.
const MODEL: f64 = 2.0;

/// How far two volumes that should be one may differ, as a share of the larger.
const SAME: f64 = 1e-5;

/// A segment of a closed profile.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Stroke {
    /// The line from `start` to `end`.
    Line {
        /// Its start.
        start: Point3,
        /// Its end.
        end: Point3,
    },
    /// The arc of `radius` about `centre`, counter-clockwise about the unit `axis` from the
    /// unit direction `reference` through `angle` radians (less than half a turn).
    Arc {
        /// Its centre.
        centre: Point3,
        /// Its axis.
        axis: Vec3,
        /// The direction of its start from the centre.
        reference: Vec3,
        /// Its radius.
        radius: f64,
        /// The angle it turns through.
        angle: f64,
    },
}

/// A tool of the construction: a closed planar profile swept `distance` along the unit
/// `direction`, square to its plane.
#[derive(Debug, Clone, PartialEq)]
pub struct Prism {
    /// The profile, each stroke starting where the one before it ends.
    pub profile: Vec<Stroke>,
    /// The direction of the sweep.
    pub direction: Vec3,
    /// The length of the sweep.
    pub distance: f64,
}

/// An end of the chain where the picked edge runs tangentially into the foot of a wall: the
/// local model the executives round there, and the wedge its piece is kept in.
#[derive(Debug, Clone, PartialEq)]
pub struct TangentEnd {
    /// The touch point.
    pub touch: Point3,
    /// The local model below the face: the trace of the body's side below the face behind the
    /// touch point, the edge's ahead of it, closed inwards, swept down from the face.
    pub lower: Prism,
    /// The local model above the face: the trace of the body's side above the face behind the
    /// touch point, the wall's ahead of it, closed inwards, swept up from the face.
    pub upper: Prism,
    /// The ends of the local model's edge to round: the touch point, and the far end.
    pub edge: [Point3; 2],
    /// The wedge, from a little behind the touch point along the wall to a section of the edge
    /// ahead of it, below the face: where the
    /// local model's round is the result.
    pub wedge: Prism,
    /// The wedge through both sides of the face: where the body has to be the local model.
    pub around: Prism,
}

/// The tools of the construction (see the module's note).
#[derive(Debug, Clone, PartialEq)]
pub struct WallCarriedDown {
    /// The unit normal of the face the round rolls on, out of the body.
    pub up: Vec3,
    /// A point of that face's plane.
    pub level: Point3,
    /// Everything above the face, past the body's extent.
    pub above: Prism,
    /// Everything deeper below the face than the round may reach.
    pub deep: Prism,
    /// The slab on the face that holds the walls' foot.
    pub foot: Prism,
    /// That slab's height: how far up the walls have to stand upright.
    pub foot_height: f64,
    /// The move that carries the foot down through the round's band, as a matrix whose
    /// fourth row is the translation.
    pub down: [[f64; 4]; 4],
    /// The distance under which two points of the plan are one.
    pub tol: f64,
    /// The tangent ends.
    pub ends: Vec<TangentEnd>,
    /// The edges, not picked, the chain is carried on along to a tangent end, each with the
    /// index of the picked edge it goes on from.
    pub carried_on: Vec<(EdgeId, usize)>,
    /// An estimate of the largest radius whose contact line is on its face at every end where
    /// this one's is off it: the least width of the face there, square to the edge up to the
    /// wall's trace; 0 where that trace is not met ([`plan_off_the_face`]). Not shown to build.
    pub fits: f64,
    /// The middle of the picked edge at the end that estimate is for.
    pub at: Point3,
}

/// Where a contact point off its face counts as the event of the module's note.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OffTheFace {
    /// Only where the way to it from the edge meets the trace of the wall at the touch point.
    UnderThatWall,
    /// Wherever it is off the face: it may be under another part of the same wall, or off the
    /// face for a reason of its own.
    Anywhere,
}

/// The plan of the round of radius `size` on `edges`; `None` where the event does not hold or
/// the construction does not apply (see the module's note).
///
/// # Errors
/// The kernel's errors from the topology walks, the evaluations, the bounding box and the
/// face classifications; a cancellation.
pub fn plan(
    k: &Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    size: f64,
) -> Result<Option<WallCarriedDown>> {
    plan_where(k, b, edges, size, OffTheFace::UnderThatWall)
}

/// [`plan`] where a contact point is off the face, though the way to it does not meet the trace
/// of the wall at the touch point: it may be under a face that carries the wall on, or beside a
/// second wall. The executives build some of these rounds, so this is for one they refused.
///
/// # Errors
/// As [`plan`]'s.
pub fn plan_off_the_face(
    k: &Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    size: f64,
) -> Result<Option<WallCarriedDown>> {
    plan_where(k, b, edges, size, OffTheFace::Anywhere)
}

/// [`plan`], a contact point off its face counting as `counts` says.
fn plan_where(
    k: &Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    size: f64,
    counts: OffTheFace,
) -> Result<Option<WallCarriedDown>> {
    if !(size > 0.0 && size.is_finite()) || edges.is_empty() {
        return Ok(None);
    }
    let Some(chain) = chain_of(k, b, edges)? else {
        return Ok(None);
    };
    if chain.ends.is_empty() {
        return Ok(None);
    }
    let extent = calculate_bounding_box(k, &mut *b, BoundingBoxOptions::default())?;
    let diagonal = extent.size().length();
    if !(diagonal > 0.0 && diagonal.is_finite()) {
        return Ok(None);
    }
    let tol = (diagonal * 1e-7).max(10.0 * brep_zone_tol_3d(k, b, SmallTopoType::default()));
    let Some(ground) = ground_of(k, b, edges, tol)? else {
        return Ok(None);
    };
    let contact = Contact {
        up: ground.up,
        size,
        tol,
        counts,
    };
    let mut ends = Vec::new();
    let mut carried_on = Vec::new();
    // the event's least width, and where
    let mut event: Option<(f64, Point3)> = None;
    let mut under = |width: f64, e: EdgeId, b: &Brep| -> Result<()> {
        if event.is_none_or(|(least, _)| width < least) {
            if let Some([_, middle, _]) = marks_of(k, b, e)? {
                event = Some((width, middle));
            }
        }
        Ok(())
    };
    for &(v, index) in &chain.ends {
        k.check_cancelled(OP)?;
        let (Some(&e), Some(&(top, side))) = (edges.get(index), ground.sides.get(index)) else {
            return Ok(None);
        };
        if let Some((end, wall)) =
            tangent_end(k, b, &ground, &chain.picked, v, e, top, side, size, tol)?
        {
            ends.push(end);
            // the contact line still under the wall at the far end of the edge that touches it
            let Some(far) = far_vertex(b, e, v)? else {
                return Ok(None);
            };
            let far = vertex::point(b, far)?;
            if let Some(width) = runs_under(k, b, e, top, side, far, &wall, contact)? {
                under(width, e, b)?;
            }
            continue;
        }
        // a smooth vertex one edge short of a touch point, the face narrower there than the
        // radius: carried on to the touch point
        let Some((next, far, next_side)) = goes_on(k, b, &ground, &chain.picked, v, e, top)? else {
            continue;
        };
        if chain.vertices.contains(&far) {
            continue;
        }
        let Some((end, wall)) = tangent_end(
            k,
            b,
            &ground,
            &chain.picked,
            far,
            next,
            top,
            next_side,
            size,
            tol,
        )?
        else {
            continue;
        };
        let at = vertex::point(b, v)?;
        if let Some(width) = runs_under(k, b, e, top, side, at, &wall, contact)? {
            ends.push(end);
            carried_on.push((next, index));
            under(width, e, b)?;
        }
    }
    let Some((fits, at)) = event else {
        return Ok(None);
    };
    let reach = 2.0 * diagonal + 10.0 * size;
    let up = ground.up;
    let Some(u) = square_to(up) else {
        return Ok(None);
    };
    let v = up.cross(u);
    let middle = (extent.min + extent.max) * 0.5;
    let centre = middle - up * (middle - ground.level).dot(up);
    // the slab of a square past the body's extent, from `from` above the face up by `height`
    let slab = |from: f64, height: f64| {
        let corner = |s: f64, t: f64| centre + up * from + u * (s * reach) + v * (t * reach);
        Prism {
            profile: polygon([
                corner(-1.0, -1.0),
                corner(1.0, -1.0),
                corner(1.0, 1.0),
                corner(-1.0, 1.0),
            ]),
            direction: up,
            distance: height,
        }
    };
    let (depth, margin) = (DEPTH * size, MARGIN * size);
    let down = up * -depth;
    Ok(Some(WallCarriedDown {
        up,
        level: ground.level,
        above: slab(0.0, reach),
        deep: slab(-(depth - margin / 2.0) - reach, reach),
        foot: slab(0.0, depth + margin),
        foot_height: depth + margin,
        down: [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [down.x, down.y, down.z, 1.0],
        ],
        tol,
        ends,
        carried_on,
        fits,
        at,
    }))
}

/// Whether the event of [`plan`] may hold for the round on `edges`, read without changing `b`:
/// at an end of their chain, or at the far end of the edge it goes on along smoothly past one,
/// an edge that is not picked leaves the vertex the way the picked edge (or that edge) does.
/// Only where it does can [`plan`] apply, so a caller asks this before it copies the body.
///
/// # Errors
/// The kernel's errors from the topology walks and the evaluations; a cancellation.
pub fn may_apply(k: &Kernel, b: &Brep, edges: &[EdgeId]) -> Result<bool> {
    let Some(chain) = chain_of(k, b, edges)? else {
        return Ok(false);
    };
    for &(v, index) in &chain.ends {
        k.check_cancelled(OP)?;
        let Some(&e) = edges.get(index) else {
            return Ok(false);
        };
        if leaves_alongside(k, b, &chain.picked, v, e)? {
            return Ok(true);
        }
        let at = vertex::point(b, v)?;
        let Some((_, back)) = leaves(k, b, e, at)? else {
            continue;
        };
        for g in vertex::edges(b, v, None)? {
            if g == e || chain.picked.contains(&g) {
                continue;
            }
            let Some((_, along)) = leaves(k, b, g, at)? else {
                continue;
            };
            if !same_way(along, -back) {
                continue;
            }
            if let Some(far) = far_vertex(b, g, v)? {
                if leaves_alongside(k, b, &chain.picked, far, g)? {
                    return Ok(true);
                }
            }
        }
    }
    Ok(false)
}

/// Whether an edge of `b` other than `e`, not among `picked`, leaves `e`'s end vertex `v` the
/// way `e` does.
fn leaves_alongside(
    k: &Kernel,
    b: &Brep,
    picked: &BTreeSet<EdgeId>,
    v: VertexId,
    e: EdgeId,
) -> Result<bool> {
    let at = vertex::point(b, v)?;
    let Some((_, ahead)) = leaves(k, b, e, at)? else {
        return Ok(false);
    };
    for g in vertex::edges(b, v, None)? {
        if g == e || picked.contains(&g) {
            continue;
        }
        if leaves(k, b, g, at)?.is_some_and(|(_, along)| same_way(along, ahead)) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The face's normal, the radius, the distance under which two points are one and where a contact
/// point off the face counts, as the plan's tests read them.
#[derive(Clone, Copy)]
struct Contact {
    up: Vec3,
    size: f64,
    tol: f64,
    counts: OffTheFace,
}

/// Whether the round's contact point at the point `at` of picked edge `e` (on face `top`, its
/// side face `side`) is off `top` under `wall`: `at` moved `size` along `top`, square to the edge
/// and away from the side face, lies off `top` and the segment to it meets `wall`'s trace before
/// reaching it. Where it does, the width of `top` there in that direction up to `wall`'s trace;
/// else `None`, or, where a point off the face counts [anywhere](OffTheFace::Anywhere), the width
/// up to that trace, 0 where there is none.
fn runs_under(
    k: &Kernel,
    b: &mut Brep,
    e: EdgeId,
    top: FaceId,
    side: FaceId,
    at: Point3,
    wall: &Trace,
    contact: Contact,
) -> Result<Option<f64>> {
    let Contact {
        up,
        size,
        tol,
        counts,
    } = contact;
    let Some((t, _)) = leaves(k, b, e, at)? else {
        return Ok(None);
    };
    let Some(out) = outward_at(k, b, e, side, t)? else {
        return Ok(None);
    };
    let Ok(inward) = (-(out - up * out.dot(up))).unitize() else {
        return Ok(None);
    };
    if point_on_face(k, b, top, at + inward * size, tol)?.is_some() {
        return Ok(None);
    }
    // `at + inward * size` may be off `top` for another reason (for instance, `at` itself is a
    // tangent end against a second wall at the other end of `e`, or a cutout opens beside `at`).
    // It runs under `wall` only where the segment from `at` to the contact point crosses `wall`'s
    // trace.
    let width = wall.across(at, inward, up);
    Ok(match counts {
        OffTheFace::UnderThatWall => width.filter(|w| *w < size + tol),
        OffTheFace::Anywhere => Some(width.unwrap_or(0.0)),
    })
}

/// The edge of `b` between the points `ends`, either way round; `None` where there is none.
/// `tol` is the distance under which two points are one.
///
/// # Errors
/// The kernel's errors from the topology walks.
pub fn edge_between(b: &Brep, ends: [Point3; 2], tol: f64) -> Result<Option<EdgeId>> {
    let [from, to] = ends;
    let near = |p: Point3, q: Point3| (p - q).length() <= tol;
    for e in b.edge_list().to_vec() {
        let (Some(s), Some(t)) = edge::start_end_vertices(b, e)? else {
            continue;
        };
        let (s, t) = (vertex::point(b, s)?, vertex::point(b, t)?);
        if (near(s, from) && near(t, to)) || (near(s, to) && near(t, from)) {
            return Ok(Some(e));
        }
    }
    Ok(None)
}

/// Edge `e`'s two ends and its middle; `None` for an edge without a curve.
///
/// # Errors
/// The kernel's errors from the evaluations.
pub fn marks_of(k: &Kernel, b: &Brep, e: EdgeId) -> Result<Option<[Point3; 3]>> {
    let Some(curve) = edge::evaluation_curve(b, e)? else {
        return Ok(None);
    };
    let interval = b.edge(e)?.interval;
    Ok(Some([
        curve.evaluate_point(k, interval.evaluate(0.0))?,
        curve.evaluate_point(k, interval.evaluate(0.5))?,
        curve.evaluate_point(k, interval.evaluate(1.0))?,
    ]))
}

/// Whether every one of `points` lies on edge `e`, to within `tol`.
///
/// # Errors
/// The kernel's errors from the closest-point drops.
pub fn lie_on(k: &Kernel, b: &Brep, e: EdgeId, points: &[Point3], tol: f64) -> Result<bool> {
    for &p in points {
        if edge_closest_point(k, b, e, p)?.closest.distance > tol {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Whether the volumes `a` and `b` are one: the body's inside a wedge and its local model's.
#[must_use]
pub fn same_volume(a: f64, b: f64) -> bool {
    let apart = (a - b).abs();
    apart.is_finite() && apart <= SAME * a.max(b)
}

/// Whether every face of `b` is a plane square to the unit `up` at `level` or `height` above
/// it, or upright (a plane holding `up`, a circular cylinder along it): `b` is then the prism
/// of its section between those two planes. `tol` is the distance under which two levels are
/// one.
///
/// # Errors
/// The kernel's errors from reading the faces' surfaces.
pub fn stands_upright(b: &Brep, up: Vec3, level: Point3, height: f64, tol: f64) -> Result<bool> {
    for f in b.faces().ids().collect::<Vec<_>>() {
        let fits = match support_of(b, f)? {
            Some(Support::Plane(o, n)) => {
                let above = (o - level).dot(up);
                n.dot(up).abs() <= LEAN
                    || (n.cross(up).length() <= LEAN
                        && (above.abs() <= tol || (above - height).abs() <= tol))
            }
            Some(Support::Cylinder(_, a, _)) => a.cross(up).length() <= LEAN,
            None => false,
        };
        if !fits {
            return Ok(false);
        }
    }
    Ok(true)
}

/// The picked edges' chain: the vertices of its ends (each the end of one picked edge), with the
/// index of that edge, in the order the edges reach them; every vertex a picked edge ends at;
/// and the picked edges. Closed edges have no end. `None` where an edge lacks a vertex.
struct Chain {
    ends: Vec<(VertexId, usize)>,
    vertices: BTreeSet<VertexId>,
    picked: BTreeSet<EdgeId>,
}

/// The [`Chain`] of `edges`, each vertex counted by a lookup.
fn chain_of(k: &Kernel, b: &Brep, edges: &[EdgeId]) -> Result<Option<Chain>> {
    // each vertex: how many picked edges end at it, and the first of them
    let mut counted: BTreeMap<VertexId, (usize, usize)> = BTreeMap::new();
    let mut order = Vec::new();
    for (index, &e) in edges.iter().enumerate() {
        k.check_cancelled(OP)?;
        let (start, end) = edge::start_end_vertices(b, e)?;
        let (Some(start), Some(end)) = (start, end) else {
            return Ok(None);
        };
        if start == end {
            continue;
        }
        for v in [start, end] {
            counted
                .entry(v)
                .and_modify(|(count, _)| *count += 1)
                .or_insert_with(|| {
                    order.push(v);
                    (1, index)
                });
        }
    }
    let ends = order
        .iter()
        .filter_map(|v| match counted.get(v) {
            Some(&(1, index)) => Some((*v, index)),
            _ => None,
        })
        .collect();
    Ok(Some(Chain {
        ends,
        vertices: counted.into_keys().collect(),
        picked: edges.iter().copied().collect(),
    }))
}

/// Whether the unit directions `a` and `b` are one, to within [`LEAN`] in the sine of the angle
/// between them.
fn same_way(a: Vec3, b: Vec3) -> bool {
    a.dot(b) > 0.0 && a.cross(b).length() <= LEAN
}

/// The face the rounds roll on: its unit outward normal, a point of its plane and, for each
/// picked edge, its face on that plane and its side face.
struct Ground {
    up: Vec3,
    level: Point3,
    sides: Vec<(FaceId, FaceId)>,
}

/// The [`Ground`] of `edges`: one plane that a face of every edge lies on, out of the body the
/// same way, every other face upright on it; `None` where there is none.
fn ground_of(k: &Kernel, b: &mut Brep, edges: &[EdgeId], tol: f64) -> Result<Option<Ground>> {
    let Some(&e0) = edges.first() else {
        return Ok(None);
    };
    'candidates: for f0 in faces_of(b, e0)? {
        let Some(Support::Plane(level, _)) = support_of(b, f0)? else {
            continue;
        };
        let Some(up) = outward_of(k, b, e0, f0)? else {
            continue;
        };
        let Ok(up) = up.unitize() else {
            continue;
        };
        let mut sides = Vec::new();
        for &e in edges {
            let faces = faces_of(b, e)?;
            let &[first, second] = faces.as_slice() else {
                continue 'candidates;
            };
            let mut found = None;
            for (top, side) in [(first, second), (second, first)] {
                let Some(Support::Plane(o, n)) = support_of(b, top)? else {
                    continue;
                };
                if n.cross(up).length() > LEAN || (o - level).dot(up).abs() > tol {
                    continue;
                }
                let out = outward_of(k, b, e, top)?;
                if out.is_some_and(|n| n.dot(up) > 0.0) && upright(b, side, up)? {
                    found = Some((top, side));
                    break;
                }
            }
            let Some(found) = found else {
                continue 'candidates;
            };
            sides.push(found);
        }
        return Ok(Some(Ground { up, level, sides }));
    }
    Ok(None)
}

/// The line or circle an upright face stands on in the plane of the face the round rolls on.
#[derive(Clone, Copy)]
enum Trace {
    Line { through: Point3, along: Vec3 },
    Circle { centre: Point3, radius: f64 },
}

impl Trace {
    /// The trace of upright face `f` through `at`, a point of the plane: the line along a
    /// plane, the circle about a cylinder's axis, through `at` itself. `None` where `f` is
    /// neither a plane nor a cylinder, or its surface is further than `tol` from `at`.
    fn of(b: &Brep, f: FaceId, at: Point3, up: Vec3, tol: f64) -> Result<Option<Self>> {
        Ok(match support_of(b, f)? {
            Some(Support::Plane(o, n)) => match up.cross(n).unitize() {
                Ok(along) if (at - o).dot(n).abs() <= tol => {
                    Some(Self::Line { through: at, along })
                }
                _ => None,
            },
            Some(Support::Cylinder(o, a, radius)) => {
                let centre = o + a * (at - o).dot(a);
                let centre = centre - up * (centre - at).dot(up);
                // the circle through `at`, so the traces of a local model meet in one point
                // where a vertex lies off its faces by the body's tolerance
                let reach = (at - centre).length();
                (reach - radius).abs().le(&tol).then_some(Self::Circle {
                    centre,
                    radius: reach,
                })
            }
            None => None,
        })
    }

    /// How far from `p`, a point of the plane, along the unit direction `n` in it the trace is
    /// first met; `None` where it is not met ahead.
    fn across(&self, p: Point3, n: Vec3, up: Vec3) -> Option<f64> {
        let t = match *self {
            Self::Line { through, along } => {
                let turn = n.cross(along).dot(up);
                if turn.abs() <= LEAN {
                    return None;
                }
                (through - p).cross(along).dot(up) / turn
            }
            Self::Circle { centre, radius } => {
                let d = p - centre;
                let half = d.dot(n);
                let disc = half * half - (d.dot(d) - radius * radius);
                if disc < 0.0 {
                    return None;
                }
                let root = disc.sqrt();
                let near = -half - root;
                if near > 0.0 {
                    near
                } else {
                    -half + root
                }
            }
        };
        (t.is_finite() && t > 0.0).then_some(t)
    }

    /// The unit normal of the trace at its point `p`, on the side `inward` points to.
    fn normal(&self, p: Point3, up: Vec3, inward: Vec3) -> Option<Vec3> {
        let n = match *self {
            Self::Line { along, .. } => up.cross(along),
            Self::Circle { centre, .. } => centre - p,
        }
        .unitize()
        .ok()?;
        Some(if n.dot(inward) >= 0.0 { n } else { -n })
    }

    /// The curvature of the trace, positive where it curves to the side `inward` points to at
    /// its point `p`.
    fn curvature(&self, p: Point3, inward: Vec3) -> f64 {
        match *self {
            Self::Line { .. } => 0.0,
            Self::Circle { centre, radius } => {
                if (centre - p).dot(inward) >= 0.0 {
                    1.0 / radius
                } else {
                    -1.0 / radius
                }
            }
        }
    }

    /// The point `length` along the trace from its point `p`, the way `direction` points.
    fn walk(&self, p: Point3, up: Vec3, direction: Vec3, length: f64) -> Point3 {
        match *self {
            Self::Line { along, .. } => {
                p + along
                    * if along.dot(direction) >= 0.0 {
                        length
                    } else {
                        -length
                    }
            }
            Self::Circle { centre, radius } => {
                let radial = p - centre;
                let turned = up.cross(radial);
                let angle = if turned.dot(direction) >= 0.0 {
                    length
                } else {
                    -length
                } / radius;
                centre + radial * det::cos(angle) + turned * det::sin(angle)
            }
        }
    }

    /// The stroke along the trace between its points `start` and `end`; `None` for an arc
    /// without a direction or a turn.
    fn stroke(&self, start: Point3, end: Point3, up: Vec3) -> Option<Stroke> {
        match *self {
            Self::Line { .. } => Some(Stroke::Line { start, end }),
            Self::Circle { centre, radius } => {
                let (from, to) = (start - centre, end - centre);
                let reference = from.unitize().ok()?;
                let along = to.unitize().ok()?;
                let angle = det::acos(reference.dot(along).clamp(-1.0, 1.0));
                if !angle.is_finite() || angle <= 0.0 {
                    return None;
                }
                Some(Stroke::Arc {
                    centre,
                    axis: if from.cross(to).dot(up) >= 0.0 {
                        up
                    } else {
                        -up
                    },
                    reference,
                    radius,
                    angle,
                })
            }
        }
    }

    /// Whether the trace can be followed `length` along: a circle no further than [`TURN`].
    fn follows(&self, length: f64) -> bool {
        match *self {
            Self::Line { .. } => true,
            Self::Circle { radius, .. } => length <= TURN * radius,
        }
    }

    /// Whether a band [`WIDTH`]` * size` wide on the side `inward` points to at `p` stays clear
    /// of a circle's centre.
    fn takes_band(&self, p: Point3, inward: Vec3, size: f64) -> bool {
        match *self {
            Self::Line { .. } => true,
            Self::Circle { centre, radius } => {
                (centre - p).dot(inward) < 0.0 || WIDTH * size <= 0.8 * radius
            }
        }
    }
}

/// The closed polygon through `corners`.
fn polygon(corners: [Point3; 4]) -> Vec<Stroke> {
    let [a, b, c, d] = corners;
    [(a, b), (b, c), (c, d), (d, a)]
        .into_iter()
        .map(|(start, end)| Stroke::Line { start, end })
        .collect()
}

/// The tangent end of picked edge `e` at its vertex `v`, `top` its face on the ground and
/// `side` its side face, with the trace of the wall it runs into; `None` where `v` is not one:
/// no foot edge of an upright wall leaves `v` along `top` the way `e` does, the wall's trace
/// does not curve away from `e`'s into the body, or a local model of the size the radius needs
/// does not fit the traces.
#[allow(clippy::too_many_arguments, clippy::too_many_lines)] // one end, laid out in order
fn tangent_end(
    k: &Kernel,
    b: &mut Brep,
    ground: &Ground,
    picked: &BTreeSet<EdgeId>,
    v: VertexId,
    e: EdgeId,
    top: FaceId,
    side: FaceId,
    size: f64,
    tol: f64,
) -> Result<Option<(TangentEnd, Trace)>> {
    let up = ground.up;
    let touch = vertex::point(b, v)?;
    let Some((at, ahead)) = leaves(k, b, e, touch)? else {
        return Ok(None);
    };
    if ahead.dot(up).abs() > LEAN {
        return Ok(None);
    }
    let Some(out) = outward_at(k, b, e, side, at)? else {
        return Ok(None);
    };
    if out.dot(up).abs() > LEAN || out.dot(ahead).abs() > LEAN {
        return Ok(None);
    }
    let Ok(inward) = (-(out - up * out.dot(up))).unitize() else {
        return Ok(None);
    };
    // the wall's foot edge: along the same face from the same vertex the same way, its wall
    // facing as the side face does
    let mut found = None;
    for g in vertex::edges(b, v, Some(top))? {
        if g == e || picked.contains(&g) {
            continue;
        }
        let faces = faces_of(b, g)?;
        let Some(&wall) = faces.iter().find(|&&f| f != top) else {
            continue;
        };
        if faces.len() != 2 || wall == side || !upright(b, wall, up)? {
            continue;
        }
        let Some((at_g, along)) = leaves(k, b, g, touch)? else {
            continue;
        };
        if !same_way(along, ahead) {
            continue;
        }
        let Some(out_g) = outward_at(k, b, g, wall, at_g)? else {
            continue;
        };
        if !same_way(out_g, out) {
            continue;
        }
        let Some(far) = far_vertex(b, g, v)? else {
            continue;
        };
        found = Some((wall, (vertex::point(b, far)? - touch).length()));
        break;
    }
    let Some((wall, foot_length)) = found else {
        return Ok(None);
    };
    let (Some(edge_trace), Some(wall_trace)) = (
        Trace::of(b, side, touch, up, tol)?,
        Trace::of(b, wall, touch, up, tol)?,
    ) else {
        return Ok(None);
    };
    let Some(far) = far_vertex(b, e, v)? else {
        return Ok(None);
    };
    let edge_length = (vertex::point(b, far)? - touch).length();
    // the face between the two traces is bend * s^2 / 2 wide at s from the touch point; the
    // contact line comes out from under the wall where that is the radius
    let bend = wall_trace.curvature(touch, inward) - edge_trace.curvature(touch, inward);
    if !bend.is_finite() || bend * size < 8e-4 {
        return Ok(None);
    }
    let out_at = (2.0 * size / bend).sqrt();
    let ahead_by = 1.5 * out_at + 2.0 * size;
    let behind_by = WIDTH * size;
    let width = WIDTH * size;
    if !(edge_trace.follows(ahead_by)
        && wall_trace.follows(ahead_by)
        && edge_trace.takes_band(touch, inward, size)
        && wall_trace.takes_band(touch, inward, size))
    {
        return Ok(None);
    }
    // the wedge: wide enough at its far end for the booleans to tell the two walls apart
    let wedge_length = (WEDGE * size)
        .max((0.02 * size / bend).sqrt())
        .min(0.5 * edge_length)
        .min(0.5 * foot_length);
    let wedge_width = bend * wedge_length * wedge_length / 2.0;
    if !wedge_width.is_finite() || wedge_width < 10.0 * tol {
        return Ok(None);
    }
    let behind = -ahead;
    let lead = LEAD * wedge_length;
    // behind the touch point the wedge holds the body's own side, below the face and above it
    // (the wall's face goes on there, or the faces it meets at the touch point's vertex)
    let (Some(below), Some(above)) = (
        side_behind(k, b, v, top, touch, up, behind, lead, -size, tol)?,
        side_behind(k, b, v, top, touch, up, behind, lead, size, tol)?,
    ) else {
        return Ok(None);
    };
    if !(below.follows(behind_by)
        && above.follows(behind_by)
        && below.takes_band(touch, inward, size)
        && above.takes_band(touch, inward, size))
    {
        return Ok(None);
    }
    let back_below = below.walk(touch, up, behind, behind_by);
    let back_above = above.walk(touch, up, behind, behind_by);
    let edge_end = edge_trace.walk(touch, up, ahead, ahead_by);
    let wall_end = wall_trace.walk(touch, up, ahead, ahead_by);
    let cut = edge_trace.walk(touch, up, ahead, wedge_length);
    let start = below.walk(touch, up, behind, lead);
    let (
        Some(n_back_below),
        Some(n_back_above),
        Some(n_edge_end),
        Some(n_wall_end),
        Some(n_start),
        Some(n_cut),
    ) = (
        below.normal(back_below, up, inward),
        above.normal(back_above, up, inward),
        edge_trace.normal(edge_end, up, inward),
        wall_trace.normal(wall_end, up, inward),
        below.normal(start, up, inward),
        edge_trace.normal(cut, up, inward),
    )
    else {
        return Ok(None);
    };
    let back_in_below = back_below + n_back_below * width;
    let back_in_above = back_above + n_back_above * width;
    let edge_in = edge_end + n_edge_end * width;
    let wall_in = wall_end + n_wall_end * width;
    let (outside, inside) = (PAST * size, (1.0 + PAST) * size);
    let (Some(behind_below), Some(behind_above), Some(along_edge), Some(along_wall)) = (
        below.stroke(back_below, touch, up),
        above.stroke(back_above, touch, up),
        edge_trace.stroke(touch, edge_end, up),
        wall_trace.stroke(touch, wall_end, up),
    ) else {
        return Ok(None);
    };
    let line = |start: Point3, end: Point3| Stroke::Line { start, end };
    let depth = DEPTH * size;
    let wedge = [
        start - n_start * outside,
        start + n_start * inside,
        cut + n_cut * inside,
        cut - n_cut * outside,
    ];
    Ok(Some((
        TangentEnd {
            touch,
            lower: Prism {
                profile: vec![
                    behind_below,
                    along_edge,
                    line(edge_end, edge_in),
                    line(edge_in, back_in_below),
                    line(back_in_below, back_below),
                ],
                direction: -up,
                distance: MODEL * size,
            },
            upper: Prism {
                profile: vec![
                    behind_above,
                    along_wall,
                    line(wall_end, wall_in),
                    line(wall_in, back_in_above),
                    line(back_in_above, back_above),
                ],
                direction: up,
                distance: MODEL * size,
            },
            edge: [touch, edge_end],
            wedge: Prism {
                profile: polygon(wedge),
                direction: -up,
                distance: depth,
            },
            around: Prism {
                profile: polygon(wedge.map(|p| p - up * depth)),
                direction: up,
                distance: 2.0 * depth,
            },
        },
        wall_trace,
    )))
}

/// The trace of the body's side behind the touch point `touch` (the vertex `v`), `height` above
/// the face `top` (below it where negative): of the upright face at `v` that holds the point
/// `lead` behind the touch point along its own trace, that far above the face. The wall's face
/// where it goes on past the touch point; where the touch point is a vertex of the wall's
/// outline, or of the side's below the face, the face that meets it there. `None` where no
/// upright plane or cylinder at `v` holds it.
#[allow(clippy::too_many_arguments)] // the touch point, its frame and the point looked for
fn side_behind(
    k: &Kernel,
    b: &mut Brep,
    v: VertexId,
    top: FaceId,
    touch: Point3,
    up: Vec3,
    behind: Vec3,
    lead: f64,
    height: f64,
    tol: f64,
) -> Result<Option<Trace>> {
    for f in vertex::faces(b, v)? {
        if f == top || !upright(b, f, up)? {
            continue;
        }
        let Some(trace) = Trace::of(b, f, touch, up, tol)? else {
            continue;
        };
        let at = trace.walk(touch, up, behind, lead) + up * height;
        if point_on_face(k, b, f, at, tol)?.is_some() {
            return Ok(Some(trace));
        }
    }
    Ok(None)
}

/// The edge the chain goes on along from picked edge `e` at its vertex `v`: not picked, on the
/// same face `top`, leaving `v` smoothly the way `e` arrives, its side face upright; with its
/// far vertex and that side face.
fn goes_on(
    k: &Kernel,
    b: &mut Brep,
    ground: &Ground,
    picked: &BTreeSet<EdgeId>,
    v: VertexId,
    e: EdgeId,
    top: FaceId,
) -> Result<Option<(EdgeId, VertexId, FaceId)>> {
    let at = vertex::point(b, v)?;
    let Some((_, back)) = leaves(k, b, e, at)? else {
        return Ok(None);
    };
    for g in vertex::edges(b, v, Some(top))? {
        if g == e || picked.contains(&g) {
            continue;
        }
        let faces = faces_of(b, g)?;
        let Some(&side) = faces.iter().find(|&&f| f != top) else {
            continue;
        };
        if faces.len() != 2 || !upright(b, side, ground.up)? {
            continue;
        }
        let Some((_, along)) = leaves(k, b, g, at)? else {
            continue;
        };
        if !same_way(along, -back) {
            continue;
        }
        let Some(far) = far_vertex(b, g, v)? else {
            continue;
        };
        return Ok(Some((g, far, side)));
    }
    Ok(None)
}

/// The other end vertex of edge `e` than `v`; `None` for a closed edge or one without both.
fn far_vertex(b: &Brep, e: EdgeId, v: VertexId) -> Result<Option<VertexId>> {
    let (start, end) = edge::start_end_vertices(b, e)?;
    Ok(match (start, end) {
        (Some(s), Some(t)) if s == v && t != v => Some(t),
        (Some(s), Some(t)) if t == v && s != v => Some(s),
        _ => None,
    })
}

/// Where edge `e` leaves its end at the point `at`: the parameter of that end and the unit
/// tangent from it into the edge; `None` for an edge without a curve or a tangent there.
fn leaves(k: &Kernel, b: &Brep, e: EdgeId, at: Point3) -> Result<Option<(f64, Vec3)>> {
    let Some(curve) = edge::evaluation_curve(b, e)? else {
        return Ok(None);
    };
    let interval = b.edge(e)?.interval;
    let (low, high) = (interval.min(), interval.max());
    let at_low = (curve.evaluate_point(k, low)? - at).length()
        <= (curve.evaluate_point(k, high)? - at).length();
    let Ok(tangent) = edge::end_tangent(k, b, e, at_low)?.unitize() else {
        return Ok(None);
    };
    Ok(Some(if at_low {
        (low, tangent)
    } else {
        (high, -tangent)
    }))
}

/// A unit direction square to the unit `d`.
fn square_to(d: Vec3) -> Option<Vec3> {
    d.cross(Vec3::new(0.0, 0.0, 1.0))
        .unitize()
        .ok()
        .or_else(|| d.cross(Vec3::new(1.0, 0.0, 0.0)).unitize().ok())
}

/// Whether face `f` stands upright on a plane square to the unit `up`: a plane holding that
/// direction, or a circular cylinder along it.
fn upright(b: &Brep, f: FaceId, up: Vec3) -> Result<bool> {
    Ok(match support_of(b, f)? {
        Some(Support::Plane(_, n)) => n.dot(up).abs() <= LEAN,
        Some(Support::Cylinder(_, a, _)) => a.cross(up).length() <= LEAN,
        None => false,
    })
}

/// The outward unit normal of face `f` at parameter `t` of its edge `e`; `None` where no use
/// of `e` bounds `f`.
fn outward_at(k: &Kernel, b: &mut Brep, e: EdgeId, f: FaceId, t: f64) -> Result<Option<Vec3>> {
    for u in b.edge(e)?.edgeuses.clone() {
        let (face, n) = outward(k, b, u, t)?;
        if face == f {
            return Ok(Some(n));
        }
    }
    Ok(None)
}

/// [`outward_at`] the middle of the edge.
fn outward_of(k: &Kernel, b: &mut Brep, e: EdgeId, f: FaceId) -> Result<Option<Vec3>> {
    let t = b.edge(e)?.interval.evaluate(0.5);
    outward_at(k, b, e, f, t)
}

/// The faces of edge `e`'s edge uses.
fn faces_of(b: &Brep, e: EdgeId) -> Result<Vec<FaceId>> {
    let mut faces = Vec::new();
    for u in b.edge(e)?.edgeuses.clone() {
        let face = match eu1::faceuse(b, u)? {
            Some(fu) => b.faceuse(fu)?.face,
            None => None,
        };
        if let Some(f) = face {
            if !faces.contains(&f) {
                faces.push(f);
            }
        }
    }
    Ok(faces)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::primitive::api_primitives::{create_box, create_cylinder};

    /// How far `p`, a point of the plane, is from `trace`.
    fn distance_off(trace: &Trace, p: Point3) -> f64 {
        match *trace {
            Trace::Line { through, along } => (p - through).cross(along).length(),
            Trace::Circle { centre, radius } => ((p - centre).length() - radius).abs(),
        }
    }

    /// A plain box and a plain cylinder have no wall a picked edge runs tangentially into: no
    /// edge and no pair of their edges gets a plan, and no size that is not a positive number
    /// gets one either.
    #[test]
    fn plain_parts_get_no_plan() -> Result<()> {
        let mut k = Kernel::default();
        let mut block = create_box(&mut k, Point3::new(0.0, 0.0, 0.0), 30.0, 20.0, 10.0)?;
        let mut post = create_cylinder(&mut k, Point3::new(0.0, 0.0, 0.0), 5.0, 20.0)?;
        for b in [&mut block, &mut post] {
            let all: Vec<EdgeId> = b.edges().ids().collect();
            for (i, &e0) in all.iter().enumerate() {
                assert_eq!(plan(&k, b, &[e0], 1.0)?, None);
                for &e1 in &all[i + 1..] {
                    for size in [0.5, 1.0] {
                        assert_eq!(plan(&k, b, &[e0, e1], size)?, None);
                    }
                }
            }
            for size in [0.0, -1.0, f64::NAN, f64::INFINITY] {
                assert_eq!(plan(&k, b, &all, size)?, None, "size {size}");
            }
            // no edge leaves an end of a picked edge alongside it, so the read before the copy
            // already says no
            for &e in &all {
                assert!(!may_apply(&k, b, &[e])?);
            }
            assert!(!may_apply(&k, b, &all)?);
            assert_eq!(plan(&k, b, &[], 1.0)?, None);
            // a box is the prism of its section; so is a cylinder along its axis, and neither
            // along another direction than a face's normal
            let (up, level) = (Vec3::new(0.0, 0.0, 1.0), Point3::new(0.0, 0.0, 0.0));
            let tall = if b.faces().ids().count() == 6 {
                10.0
            } else {
                20.0
            };
            assert!(stands_upright(b, up, level, tall, 1e-9)?);
            assert!(!stands_upright(b, up, level, tall / 2.0, 1e-9)?);
            let lean = Vec3::new(0.6, 0.0, 0.8);
            assert!(!stands_upright(b, lean, level, tall, 1e-9)?);
        }
        Ok(())
    }

    /// A vertex lies off its faces by the body's tolerance (3e-6 off the wall's cylinder at one
    /// end of the part of #29160). A cylinder's trace through such a point is the circle
    /// through the point itself: the stroke between two points of the trace starts on the
    /// first and ends on the second, so the walls of a local model meet in the touch point
    /// with one tangent, not in a crossing a few microns off it, which the executives refuse
    /// as a face that narrows to a point.
    #[test]
    fn a_cylinders_trace_passes_through_a_point_just_off_it() -> Result<()> {
        let mut k = Kernel::default();
        let post = create_cylinder(&mut k, Point3::new(0.0, 0.0, 0.0), 5.0, 20.0)?;
        let up = Vec3::new(0.0, 0.0, 1.0);
        let mut side = None;
        for f in post.faces().ids() {
            if matches!(support_of(&post, f)?, Some(Support::Cylinder(..))) {
                side = Some(f);
            }
        }
        assert!(side.is_some());
        let Some(side) = side else {
            return Ok(());
        };
        for off in [-3e-6, 0.0, 3e-6] {
            let at = Point3::new(5.0 + off, 0.0, 20.0);
            let trace = Trace::of(&post, side, at, up, 1e-4)?;
            assert!(trace.is_some(), "off {off}");
            let Some(trace) = trace else {
                return Ok(());
            };
            assert!(distance_off(&trace, at) <= 1e-12, "off {off}");
            let on = trace.walk(at, up, Vec3::new(0.0, 1.0, 0.0), 2.0);
            assert!(distance_off(&trace, on) <= 1e-12, "off {off}");
            let stroke = trace.stroke(at, on, up);
            assert!(
                matches!(stroke, Some(Stroke::Arc { .. })),
                "off {off}: {stroke:?}"
            );
            let Some(Stroke::Arc {
                centre,
                axis,
                reference,
                radius,
                angle,
            }) = stroke
            else {
                return Ok(());
            };
            assert!((centre + reference * radius - at).length() <= 1e-12);
            let turned = axis.cross(reference);
            let end = centre + (reference * det::cos(angle) + turned * det::sin(angle)) * radius;
            assert!((end - on).length() <= 1e-9, "off {off}");
            assert!((angle * radius - 2.0).abs() <= 1e-9, "off {off}");
        }
        // further off than the tolerance, the face has no trace through the point
        let far = Point3::new(5.001, 0.0, 20.0);
        assert!(Trace::of(&post, side, far, up, 1e-4)?.is_none());
        Ok(())
    }

    /// Two directions are one only within [`LEAN`] in the sine of the angle between them, the
    /// bound the plan states: 0.01 rad apart (a dot product 5e-5 short of 1, which a bound of
    /// [`LEAN`] on the dot product's shortfall let through) they are not, nor are opposite
    /// ones; three-point arcs' 1e-5 rad off tangency is one direction.
    #[test]
    fn one_direction_is_within_lean_in_the_sine() {
        let a = Vec3::new(1.0, 0.0, 0.0);
        let turned = |angle: f64| Vec3::new(det::cos(angle), det::sin(angle), 0.0);
        assert!(same_way(a, a));
        assert!(same_way(a, turned(1e-5)));
        assert!(same_way(a, turned(-0.99e-4)));
        assert!(!same_way(a, turned(1.01e-4)));
        assert!(!same_way(a, turned(0.01)));
        assert!(!same_way(a, turned(-0.01)));
        assert!(!same_way(a, -a));
        assert!(!same_way(a, turned(std::f64::consts::PI - 1e-5)));
    }

    /// The width the plan names for a refusal is the distance along a direction to a wall's
    /// trace: to a line, and to a circle from outside it and from inside it; `None` where the
    /// trace is behind or missed.
    #[test]
    fn a_trace_is_met_ahead_at_its_distance() {
        let up = Vec3::new(0.0, 0.0, 1.0);
        let wall = Trace::Line {
            through: Point3::new(0.0, 2.0, 0.0),
            along: Vec3::new(1.0, 0.0, 0.0),
        };
        let p = Point3::new(5.0, 0.0, 0.0);
        let y = Vec3::new(0.0, 1.0, 0.0);
        let close = |t: Option<f64>, want: f64| t.is_some_and(|t| (t - want).abs() <= 1e-12);
        assert!(close(wall.across(p, y, up), 2.0));
        assert!(wall.across(p, -y, up).is_none());
        assert!(wall.across(p, Vec3::new(1.0, 0.0, 0.0), up).is_none());
        let slant = Vec3::new(0.6, 0.8, 0.0);
        assert!(close(wall.across(p, slant, up), 2.5));
        let ring = Trace::Circle {
            centre: Point3::new(0.0, 10.0, 0.0),
            radius: 3.0,
        };
        assert!(close(ring.across(Point3::new(0.0, 0.0, 0.0), y, up), 7.0));
        assert!(close(ring.across(Point3::new(0.0, 9.0, 0.0), y, up), 4.0));
        assert!(ring.across(Point3::new(0.0, 0.0, 0.0), -y, up).is_none());
        assert!(ring.across(Point3::new(5.0, 0.0, 0.0), y, up).is_none());
    }
}
