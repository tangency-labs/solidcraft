//! An End whose end face runs on smoothly into the next face before the round's rail ends.
//!
//! A slot cut through a plate and the wall on it, its upright edge rounded, leaves such an end: the
//! straight rim of the slot is rounded, and the round ends on the upright's round F, which runs on
//! into the wall H across a smooth seam. The rim's face S narrows to a point there, between the rim
//! and F's foot on S. A small round's rail on S ends on that foot. A larger one passes the foot's
//! far end W and ends on H's foot, so no one face holds the End.
//!
//! F and H are one smooth surface along the seam, and both run on past W under S. The round cuts
//! the seam's line, run on past W, at S': the rib runs on F to S' and on H from there, and the cap
//! is one face on each, split along the line from S' to W ([`SeamEnd`]). Its edge on S is in two
//! pieces, on F's foot and on H's, meeting at W ([`cap_edges_past`]). That is the Roll-over's End
//! across the cliff's tangent seam ([`crate::blend::blend_corner::rollover::seam_end`]), with a
//! round's cylinder in place of its torus.
//!
//! S' is in closed form: the round of a straight edge between two planes is a cylinder, and a line
//! meets a cylinder in a quadratic. Which End is built is read off the geometry before the trace:
//! W lies on the strip of S that the round takes off ([`run_on_seam`]), and the rail on the round's
//! other face G stays on G up to F run on ([`rail_end`]).
//!
//! In a narrow slot G stops short of that, at the slot's inner corner: an edge N, concave, with the
//! slot's next wall K behind it. The rail then ends on N, and the End lies on K, run on into the
//! part, up to where K meets F run on, at the point T of all three ([`past_inner_corner`]). F's foot
//! on G and the rail both end on N, and what G keeps is in two parts. The cap has a third face, on
//! K, between the rib, N and the curve where F and K meet
//! ([`FilletCorner::inner_cap`](crate::blend::fillet_corner::p3::FilletCorner)). This holds for a
//! small round too, whose rail on S ends on F's foot.
//!
//! Not upstream. No recursion.

use super::{cylinder_of, tangent_leaving, turned_back_vertex, TurnedBack};
use crate::blend::blend_corner::end::side_edgeuse_across_end_face_run_on;
use crate::blend::blend_corner::rollover::SeamEnd;
use crate::blend::fillet_geom::p1::{FilletBrep, FilletCornerId, FilletEdgeType};
use crate::blend::fillet_overflow::outward_plane;
use crate::blend::fillet_solver::p1::{
    FilletSolver, FilletSurfaceGenerator, FilletSurfaceGeneratorType,
};
use crate::blend::fillet_solver::p5::is_concave_edge;
use crate::blend::fillet_tangent_rollover::planar_section;
use crate::error::Result;
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3};
use crate::surface::surface::SurfaceKind;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::{edge, Brep, EdgeId, EdgeuseId, FaceId, VertexId};

const OP: &str = "blend::fillet_corner::topology::nx1_end::run_on";

/// The round of a straight edge between two planes, as the cylinder it lies on.
struct Round {
    /// A point of the axis.
    centre: Point3,
    /// The axis's unit direction, the edge's.
    axis: Vec3,
    radius: f64,
    /// The round's contacts on the two faces, in the section through `centre`: S's first.
    contacts: [Point3; 2],
}

impl Round {
    /// `v` without its part along the axis.
    fn across(&self, v: Vec3) -> Vec3 {
        v - self.axis * v.dot(self.axis)
    }

    /// How far `p`, a point of the first contact's face, lies from the rail there towards the
    /// round's edge, `edge_point` a point of that edge; `None` where the edge is on the rail.
    fn inside_rail(&self, p: Point3, edge_point: Point3) -> Option<f64> {
        let [rail, _] = self.contacts;
        let towards_edge = self.across(edge_point - rail).unitize().ok()?;
        Some((p - rail).dot(towards_edge))
    }

    /// Whether `p` lies on the strip of the first contact's face that the round takes off, by
    /// more than `tol`.
    fn takes_off(&self, p: Point3, edge_point: Point3, tol: f64) -> bool {
        self.inside_rail(p, edge_point).is_some_and(|d| d > tol)
    }

    /// Whether `p` lies past the rail on what the round leaves of that face, by more than `tol`.
    fn leaves(&self, p: Point3, edge_point: Point3, tol: f64) -> bool {
        self.inside_rail(p, edge_point).is_some_and(|d| d < -tol)
    }

    /// Where the line from `from` along the unit `along` first meets the round, strictly between
    /// its rails by more than `tol`; `None` where it does not, or only within `tol` of `from`.
    ///
    fn first_crossing(&self, from: Point3, along: Vec3, tol: f64) -> Option<Point3> {
        let t = entry([self.centre, from], self.axis, along, self.radius)?;
        if t <= tol {
            return None;
        }
        let at = from + along * t;
        self.is_between_rails(at, tol).then_some(at)
    }

    /// Whether `at`, a point of the cylinder, lies between the round's rails by more than `tol`.
    fn is_between_rails(&self, at: Point3, tol: f64) -> bool {
        let [first, second] = self.contacts.map(|p| self.across(p - self.centre));
        let q = self.across(at - self.centre);
        let n = first.cross(second);
        first.cross(q).dot(n) > 0.0
            && q.cross(second).dot(n) > 0.0
            && q.distance(first) > tol
            && q.distance(second) > tol
    }
}

/// How far along the unit `along` the line from `from`, a point outside the cylinder about `axis`
/// through `centre`, enters it; `None` where it does not.
///
/// With `w` and `a` the parts of `from - centre` and `along` square to the axis, the line's
/// point at `t` is on the cylinder where `|w + t a| = radius`. `from` is outside it, so the
/// first root ahead is the nearer one, taken in the form without cancellation. The discriminant is
/// `|a|^2 radius^2 - |w x a|^2`, which does not grow with the way to the cylinder.
fn entry([centre, from]: [Point3; 2], axis: Vec3, along: Vec3, radius: f64) -> Option<f64> {
    let across = |v: Vec3| v - axis * v.dot(axis);
    let (w, a) = (across(from - centre), across(along));
    let (aa, half_b) = (a.dot(a), w.dot(a));
    // (as a product: near the cylinder the squares' difference would lose the gap)
    let gap = w.length() - radius;
    let c = gap * (gap + 2.0 * radius);
    // ahead of `from`, outside and towards the axis
    let closing = c > 0.0 && half_b < 0.0;
    if !closing {
        return None;
    }
    let beside = w.cross(a);
    let disc = aa * radius * radius - beside.dot(beside);
    if disc.is_nan() || disc <= 0.0 {
        return None;
    }
    let t = c / (disc.sqrt() - half_b);
    (!t.is_nan()).then_some(t)
}

/// An End split across the seam its end face runs on over ([`run_on_seam`]).
#[derive(Debug, Clone, Copy)]
pub(super) struct RunOn {
    /// The seam's far end W on S, the next face H and the split S'.
    pub(super) seam: SeamEnd,
    /// The edge between S and H, which the rail on S ends on.
    pub(super) foot: EdgeId,
}

/// An End past an inner corner of the face G one rail runs on ([`past_inner_corner`]).
#[derive(Debug, Clone, Copy)]
pub(super) struct InnerCorner {
    /// The inner corner's edge N, which the rail on G ends on, and its use on G.
    pub(super) edge: EdgeId,
    pub(super) on_face: EdgeuseId,
    /// The wall K across N.
    pub(super) wall: FaceId,
    /// Where F's foot on G, run on, ends on N.
    pub(super) at: Point3,
    /// T, where the round, F and K meet.
    pub(super) split: Point3,
}

/// How an End leaves the one end face it would lie on alone: over the seam that face runs on
/// across, over an inner corner of the other rail's face, or both. Neither: the End is on it alone.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct EndPast {
    pub(super) run_on: Option<RunOn>,
    pub(super) inner: Option<InnerCorner>,
}

/// Where the rail on the round's face G ends.
enum RailEnd {
    /// On the line of the tangent seam between G and the end face run on.
    OnSeam,
    /// Before that, on the edge N of G: the seam's line meets N at `at`, the rail at `rail`.
    OnEdge {
        edge: EdgeId,
        at: Point3,
        rail: Point3,
    },
    /// Neither is proved.
    Unproved,
}

/// The two edges of the cap along S, from `ends[0]` to `ends[1]` through W: each on one of the
/// part's edges `originals`, whose other faces are `faces`, in the same order. The first of them
/// ends at W, where the cap is split.
///
/// # Errors
/// Those of the fillet B-rep's records.
pub(super) fn cap_edges_past(
    k: &Kernel,
    pseudo: &mut FilletBrep,
    corner: FilletCornerId,
    far: VertexId,
    ends: [VertexId; 2],
    originals: [EdgeId; 2],
    faces: [FaceId; 2],
) -> Result<(VertexId, [EdgeId; 2])> {
    let ([from, to], [first, second], [on_first, on_second]) = (ends, originals, faces);
    let at_far = TurnedBack {
        far,
        edge: first,
        face: on_first,
    };
    let middle = turned_back_vertex(k, pseudo, corner, at_far)?;
    let mut piece = |from, to, original, face| -> Result<EdgeId> {
        let e = pseudo.make_fillet_edge(Some(from), Some(to), Some(corner))?;
        let record = pseudo.fillet_edge_mut(e)?;
        record.set_fillet_edge_type(FilletEdgeType::OnEdge);
        record.set_original_edge(Some(original));
        record.set_original_face(Some(face));
        Ok(e)
    };
    let pieces = [
        piece(from, middle, first, on_first)?,
        piece(middle, to, second, on_second)?,
    ];
    Ok((middle, pieces))
}

/// Whether the edge `e` of a plane face of unit normal `normal` is proved to keep off the segment
/// `ends` of that plane by more than `tol`: along one direction of the plane, the points whose hull
/// holds the edge's curve ([`crate::curve::curve::Curve::piece_hull_points`], each with its error)
/// all lie before both ends or all past them, so the curve and the segment do too. The directions
/// tried are square to the edge's chord, square to and along the segment, and from the hull's middle
/// to the segment's. `false` where none tells them apart, and for a curve without such a hull.
///
/// # Errors
/// Those of the topology queries.
fn edge_keeps_off(
    target: &Brep,
    e: EdgeId,
    ends: [Point3; 2],
    normal: Vec3,
    tol: f64,
) -> Result<bool> {
    let ivl = edge::interval(target, e)?;
    let Some(hull) = edge::curve(target, e)?.and_then(|c| c.piece_hull_points(&ivl)) else {
        return Ok(false);
    };
    let (Some(&(first, _)), Some(&(last, _))) = (hull.first(), hull.last()) else {
        return Ok(false);
    };
    let [a, b] = ends;
    let size = hull
        .iter()
        .map(|&(p, _)| p)
        .chain(ends)
        .flat_map(|p| [p.x.abs(), p.y.abs(), p.z.abs()])
        .fold(0.0_f64, f64::max);
    let clear = tol + crate::nurbs::math::gamma(16) * size;
    // each hull point's offset from the first, so the middle's rounding is the hull's
    let count = f64::from(u32::try_from(hull.len()).unwrap_or(u32::MAX));
    let middle = hull
        .iter()
        .fold(Vec3::ZERO, |sum, &(p, _)| sum + (p - first) / count);
    let across = [normal.cross(last - first), normal.cross(b - a), b - a];
    let apart = (a - first) * 0.5 + (b - first) * 0.5 - middle;
    for direction in across.into_iter().chain([apart]) {
        let Ok(u) = direction.unitize() else {
            continue;
        };
        let (low, high) = hull
            .iter()
            .map(|&(p, error)| ((p - a).dot(u), error))
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), (h, e)| {
                (low.min(h - e), high.max(h + e))
            });
        let far = (b - a).dot(u);
        if low > far.max(0.0) + clear || high < far.min(0.0) - clear {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Where the rail of `round` on the plane G (`face`) ends ([`RailEnd`]): on the line of the tangent
/// seam `seam` between G and the end face, run on past the corner's vertex `vertex`, where
/// `end_face` holds that line up to there, and no edge of G is on the line from the vertex to that
/// end, or on the rail from the vertex's section to it where it runs past that, each proved
/// ([`edge_keeps_off`]). Where a straight edge of G crosses both ([`crossed_by`]) and every other
/// edge keeps off them up to there, on that edge.
/// Of G's two edges at the vertex, the round's own edge `blended` is a line there that the rail
/// is parallel to, and the seam lies behind the vertex. Unproved where the rail does not meet the
/// line past the vertex, or a proof fails.
///
/// # Errors
/// Those of the topology queries and the evaluations; a cancellation.
#[allow(clippy::too_many_arguments)] // the round, its face and the corner there
fn rail_end(
    k: &Kernel,
    target: &Brep,
    round: &Round,
    [face, end_face]: [FaceId; 2],
    [blended, seam]: [EdgeId; 2],
    vertex: VertexId,
    tol: f64,
) -> Result<RailEnd> {
    let Some(Ok(past)) = tangent_leaving(k, target, seam, vertex)?.map(|t| (-t).unitize()) else {
        return Ok(RailEnd::Unproved);
    };
    let from = target.vertex(vertex)?.point;
    // G holds the axis's direction, the rail and the seam: the seam's part square to the axis
    // is as far from the vertex at the rail's end as the rail is
    let [_, rail] = round.contacts;
    let (off, to_rail) = (round.across(past), round.across(rail - from));
    let reach = to_rail.dot(off) / off.dot(off);
    if !(reach > tol && reach.is_finite()) {
        return Ok(RailEnd::Unproved);
    }
    let end = from + past * reach;
    let Ok(normal) = round.axis.cross(off).unitize() else {
        return Ok(RailEnd::Unproved);
    };
    if !continuation_holds(target, end_face, from, end, tol)? {
        return Ok(RailEnd::Unproved);
    }
    // on an end face that leans back over the edge the rail ends before the vertex's section, where
    // the rails' own judgement holds
    let Some(into) = tangent_leaving(k, target, blended, vertex)? else {
        return Ok(RailEnd::Unproved);
    };
    let runs_past = (end - from).dot(into) < 0.0;
    let behind = edge::curve(target, seam)?
        .and_then(|c| c.piece_hull_points(&edge::interval(target, seam).ok()?))
        .is_some_and(|hull| {
            hull.iter()
                .all(|&(p, error)| (p - from).dot(past) - error <= tol)
        });
    if !behind {
        return Ok(RailEnd::Unproved);
    }
    // the seam's line and the rail past the vertex's section
    let paths = [[from, end], [from + to_rail, end]];
    let mut near = Vec::new();
    for e in crate::topology::face::p4::edges(target, face, None, false, None)? {
        k.check_cancelled(OP)?;
        if e == blended || e == seam {
            continue;
        }
        // (the second only where the rail runs past that section)
        for &path in paths.iter().take(1 + usize::from(runs_past)) {
            if !edge_keeps_off(target, e, path, normal, tol)? {
                near.push(e);
                break;
            }
        }
    }
    if near.is_empty() {
        return Ok(RailEnd::OnSeam);
    }
    if !runs_past {
        return Ok(RailEnd::Unproved);
    }
    for &e in &near {
        k.check_cancelled(OP)?;
        let Some([at, rail]) = crossed_by(target, e, [from, from + to_rail], end, normal, tol)?
        else {
            continue;
        };
        let mut clear = true;
        for &other in near.iter().filter(|&&other| other != e) {
            k.check_cancelled(OP)?;
            clear = clear
                && edge_keeps_off(target, other, [from, at], normal, tol)?
                && edge_keeps_off(target, other, [from + to_rail, rail], normal, tol)?;
        }
        if clear {
            return Ok(RailEnd::OnEdge { edge: e, at, rail });
        }
    }
    Ok(RailEnd::Unproved)
}

/// The ends of the edge `e` where it is proved to lie within `tol` of the line through them, by the
/// points whose hull holds its curve ([`crate::curve::curve::Curve::piece_hull_points`], each with
/// its error); `None` where it is not, for a closed edge and for a curve without such a hull.
///
/// # Errors
/// Those of the topology queries.
fn straight_edge(target: &Brep, e: EdgeId, tol: f64) -> Result<Option<[Point3; 2]>> {
    let (Some(v0), Some(v1)) = edge::start_end_vertices(target, e)? else {
        return Ok(None);
    };
    let (a, b) = (target.vertex(v0)?.point, target.vertex(v1)?.point);
    let Ok(along) = (b - a).unitize() else {
        return Ok(None);
    };
    let straight = edge::curve(target, e)?
        .and_then(|c| c.piece_hull_points(&edge::interval(target, e).ok()?))
        .is_some_and(|hull| {
            hull.iter()
                .all(|&(p, error)| (p - a).cross(along).length() + error <= tol)
        });
    Ok(straight.then_some([a, b]))
}

/// Where the straight edge `e` of a plane face of unit normal `normal` crosses the segments of that
/// plane from each of `starts` to their common end `end`, both strictly inside it and them by more
/// than `tol`, and further than that from each other. `None` where it does not, or is not proved
/// straight within `tol` by its curve's hull.
///
/// # Errors
/// Those of the topology queries.
fn crossed_by(
    target: &Brep,
    e: EdgeId,
    starts: [Point3; 2],
    end: Point3,
    normal: Vec3,
    tol: f64,
) -> Result<Option<[Point3; 2]>> {
    let Some([a, b]) = straight_edge(target, e, tol)? else {
        return Ok(None);
    };
    let length = a.distance(b);
    let Ok(along) = (b - a).unitize() else {
        return Ok(None);
    };
    let across = normal.cross(along);
    let mut found = [a; 2];
    for (at, start) in found.iter_mut().zip(starts) {
        let span = end - start;
        let t = (a - start).dot(across) / span.dot(across);
        let inside = t * span.length() > tol && (1.0 - t) * span.length() > tol;
        *at = start + span * t;
        let on = (*at - a).dot(along);
        // (a line along the edge gives no finite place, and fails the tests)
        if !(inside && on > tol && length - on > tol) {
            return Ok(None);
        }
    }
    let [first, second] = found;
    Ok((first.distance(second) > tol).then_some(found))
}

/// The End of `round` past the inner corner N (`edge`) of the plane G (`face`), its rail there
/// ending on N at `rail` and the foot on G of the end face F, a cylinder, run on, at `at`
/// ([`InnerCorner`]). K, across N, is a plane, and N is concave: beyond it the part is solid, and
/// the End on K keeps it. K lies behind all the rest of the End, by more than `tol`: the points
/// `reached` of it, and F's foot on S, `foot`.
///
/// T is the one point of the three surfaces between N and the rest. In the plane K, square to N,
/// F's section leaves N at `at` tangent to it (F touches G there) and the round's at `rail` tangent
/// to it, each bending away from N towards the other. So from `at` to `rail` F's distance from N
/// only grows and the round's only shrinks, and they are equal once: found by halving.
///
/// # Errors
/// Those of the topology queries, the concavity test and the plane's reading; a cancellation.
#[allow(clippy::too_many_arguments)] // the round, its crossing and the faces there
fn past_inner_corner(
    k: &Kernel,
    target: &mut Brep,
    round: &Round,
    [face, end_face]: [FaceId; 2],
    edge: EdgeId,
    [at, rail]: [Point3; 2],
    reached: &[Point3],
    foot: EdgeId,
    tol: f64,
) -> Result<Option<InnerCorner>> {
    let faces = edge::faces(target, edge, None)?;
    let [a, b] = faces.as_slice() else {
        return Ok(None);
    };
    let wall = if *a == face { *b } else { *a };
    let plane = target
        .face(wall)?
        .surface
        .as_ref()
        .is_some_and(|s| matches!(s.kind(), SurfaceKind::Plane(_)));
    let Some(f) = target
        .face(end_face)?
        .surface
        .as_ref()
        .and_then(cylinder_of)
    else {
        return Ok(None);
    };
    if wall == face || !plane || !is_concave_edge(k, target, edge)? {
        return Ok(None);
    }
    let Some(on_face) = edge::edgeuse_of_face(target, edge, Some(face))? else {
        return Ok(None);
    };
    let (origin, outward) = outward_plane(k, target, wall)?;
    let before = |p: Point3, error: f64| (p - origin).dot(outward) - error > tol;
    let foot_before = edge::curve(target, foot)?
        .and_then(|c| c.piece_hull_points(&edge::interval(target, foot).ok()?))
        .is_some_and(|hull| hull.iter().all(|&(p, error)| before(p, error)));
    if !foot_before || !reached.iter().all(|&p| before(p, 0.0)) {
        return Ok(None);
    }
    // square to N in K, into the part
    let along = rail - at;
    let Ok(square) = outward.cross(along).unitize() else {
        return Ok(None);
    };
    // (the round's axis is the slot's rim, along which its centre lies anywhere)
    let into = if square.dot(round.across(round.centre - rail)) > 0.0 {
        square
    } else {
        -square
    };
    let to_round = |p| entry([round.centre, p], round.axis, into, round.radius);
    let to_end_face = |p| entry([f.origin, p], f.axis, into, f.radius);
    let (mut low, mut high) = (0.0_f64, 1.0_f64);
    let mut split = None;
    // (each step halves the interval: the doubles between 0 and 1 are used up before the bound)
    for _ in 0..64 {
        let middle = 0.5 * (low + high);
        if middle <= low || middle >= high {
            break;
        }
        let p = at + along * middle;
        let round_first = match (to_round(p), to_end_face(p)) {
            (Some(r), Some(e)) => {
                split = Some(p + into * r);
                r < e
            }
            // the line passes F by, still in front of it, or the round
            (Some(_), None) => true,
            (None, Some(_)) => false,
            (None, None) => return Ok(None),
        };
        if round_first {
            high = middle;
        } else {
            low = middle;
        }
    }
    let Some(split) = split else {
        return Ok(None);
    };
    let meets = f.holds_segment(split, split, tol)
        && round.is_between_rails(split, tol)
        && split.distance(at) > tol
        && split.distance(rail) > tol;
    Ok(meets.then_some(InnerCorner {
        edge,
        on_face,
        wall,
        at,
        split,
    }))
}

/// Whether the surface of `face`, run on as itself, holds the segment from `a` to `b` within
/// `tol`: a plane that holds both ends, or a cylinder the segment is a ruling of.
fn continuation_holds(target: &Brep, face: FaceId, a: Point3, b: Point3, tol: f64) -> Result<bool> {
    let Some(surface) = target.face(face)?.surface.as_ref() else {
        return Ok(false);
    };
    if let SurfaceKind::Plane(plane) = surface.kind() {
        let (origin, normal, _) = plane.is_planar();
        let off = |p: Point3| (p - origin).dot(normal).abs();
        return Ok(off(a) <= tol && off(b) <= tol);
    }
    Ok(cylinder_of(surface).is_some_and(|c| c.holds_segment(a, b, tol)))
}

/// The round a solver rolls on, and its edge's surroundings at the corner.
struct EndRound {
    round: Round,
    /// A point of the round's edge.
    on_edge: Point3,
    /// The round's edge, and the side edge between S and the end face.
    blended: EdgeId,
    side_edge: EdgeId,
    /// S and G.
    faces: [FaceId; 2],
}

/// The round of `filleted` in closed form, its first contact on the face S that the side edge of
/// `side` bounds beside `end_face`: a round of one radius of a convex straight edge between two
/// planes, neither rail rolled off its face. `None` for every other blend.
///
/// # Errors
/// Those of the topology walks, the convexity test and the closed form's evaluations and drops.
fn end_round(
    k: &Kernel,
    target: &mut Brep,
    solver: &FilletSolver,
    filleted: EdgeuseId,
    end_face: FaceId,
    side: EdgeuseId,
    tol: f64,
) -> Result<Option<EndRound>> {
    let circular = solver
        .fsg
        .as_ref()
        .map(FilletSurfaceGenerator::fillet_surface_generator_type)
        == Some(FilletSurfaceGeneratorType::Circular);
    let (Some(blended), Some(side_edge)) = (eu1::edge(target, filleted)?, eu1::edge(target, side)?)
    else {
        return Ok(None);
    };
    // a rail that rolled off its face is no contact of the ball between the two planes
    let rolled = solver.rolled_faces.iter().any(Option::is_some)
        || solver.rolled_edges.iter().any(Option::is_some);
    if !circular
        || rolled
        || edge::is_closed(target, side_edge)?
        || is_concave_edge(k, target, blended)?
    {
        return Ok(None);
    }
    // S, the side edge's other face, one of the blend's two
    let side_faces = edge::faces(target, side_edge, None)?;
    let (Some(&rail_face), true) = (
        side_faces.iter().find(|&&f| f != end_face),
        side_faces.contains(&end_face),
    ) else {
        return Ok(None);
    };
    let [Some(u0), Some(u1)] = solver.edgeuses else {
        return Ok(None);
    };
    let (Some(f0), Some(f1)) = (eu1::face(target, u0)?, eu1::face(target, u1)?) else {
        return Ok(None);
    };
    let other = match (f0 == rail_face, f1 == rail_face) {
        (true, false) => f1,
        (false, true) => f0,
        _ => return Ok(None),
    };
    let mut offsets = [0.0; 2];
    for (i, offset) in offsets.iter_mut().enumerate() {
        let Some(slot) = solver.surface(i)? else {
            return Ok(None);
        };
        *offset = slot.surface.offset_distance();
    }
    let [a, b] = offsets.map(f64::abs);
    if a.to_bits() != b.to_bits() || !(a > tol && a.is_finite()) {
        return Ok(None);
    }
    let Some(section) = planar_section(k, target, blended, [f0, f1], offsets)? else {
        return Ok(None);
    };
    let [offset0, offset1] = offsets;
    let (Some(on0), Some(on1)) = (section.contact(0, offset0), section.contact(1, offset1)) else {
        return Ok(None);
    };
    Ok(Some(EndRound {
        round: Round {
            centre: section.m + section.x * section.centre.0 + section.y * section.centre.1,
            axis: section.d,
            radius: a,
            contacts: if f0 == rail_face {
                [on0, on1]
            } else {
                [on1, on0]
            },
        },
        on_edge: section.m,
        blended,
        side_edge,
        faces: [rail_face, other],
    }))
}

/// How the End of the round of `filleted` at `vertex` leaves the end face F alone ([`EndPast`]),
/// `side` the side edge between F and the face S of one rail, `tangent_seam` the edge between F and
/// the face G of the other. Nothing for every other blend than [`end_round`]'s, and where neither
/// holds:
/// - the rail on S passes W, the far end of the side edge, and ends on the foot of the face H that
///   F runs on into ([`run_on_seam`]). Where W is on the strip of S the round takes off, by more
///   than `tol`, and that is not proved, nothing is; within `tol` of the rail, the rail ends at W,
///   and beyond, on the side edge, and the End does not reach H.
/// - the rail on G ends on an inner corner of G ([`past_inner_corner`]) and not on the tangent
///   seam run on ([`rail_end`]). Where neither is proved, nothing is.
///
/// # Errors
/// Those of the topology walks, the convexity and tangency tests and the closed form's evaluations
/// and drops; a cancellation.
#[allow(clippy::too_many_arguments)] // the corner, as `finish_nx1_end` holds it
pub(super) fn end_past(
    k: &Kernel,
    target: &mut Brep,
    solver: &FilletSolver,
    filleted: EdgeuseId,
    vertex: VertexId,
    end_face: FaceId,
    tangent_seam: EdgeId,
    side: EdgeuseId,
    tangency_tol_deg: f64,
    tol: f64,
) -> Result<EndPast> {
    let alone = EndPast::default();
    let Some(at) = end_round(k, target, solver, filleted, end_face, side, tol)? else {
        return Ok(alone);
    };
    let far = match edge::start_end_vertices(target, at.side_edge)? {
        (Some(a), Some(b)) if a == vertex && b != vertex => b,
        (Some(a), Some(b)) if b == vertex && a != vertex => a,
        _ => return Ok(alone),
    };
    let far_point = target.vertex(far)?.point;
    let mut reached = Some(Vec::new());
    let run_on = if at.round.takes_off(far_point, at.on_edge, tol) {
        let Some((run_on, rail)) =
            run_on_seam(k, target, &at, end_face, side, far, tangency_tol_deg, tol)?
        else {
            return Ok(alone);
        };
        reached = rail.map(|rail| vec![run_on.seam.split, rail]);
        Some(run_on)
    } else {
        None
    };
    let [_, other] = at.faces;
    let faces = [other, end_face];
    let seams = [at.blended, tangent_seam];
    match rail_end(k, target, &at.round, faces, seams, vertex, tol)? {
        RailEnd::OnSeam => Ok(EndPast {
            run_on,
            inner: None,
        }),
        RailEnd::OnEdge { edge, at: on, rail } => {
            let (round, foot) = (&at.round, at.side_edge);
            let ends = [on, rail];
            let inner = match reached {
                Some(reached) => {
                    past_inner_corner(k, target, round, faces, edge, ends, &reached, foot, tol)?
                }
                None => None,
            };
            Ok(if inner.is_some() {
                EndPast { run_on, inner }
            } else {
                alone
            })
        }
        RailEnd::Unproved => Ok(alone),
    }
}

/// Where the End of the round `at` is split, its rail on S (the first of its faces) passing W
/// (`far`), the far end of the side edge between S and the end face F ([`RunOn`], the seam's wall
/// the face H that F runs on into), and where that rail ends on H's foot, where that foot is
/// proved straight ([`straight_edge`]). `None` wherever the End is not that one:
/// - three edges meet at W, F runs on smoothly into H across one, the seam, and S meets H at a
///   sharp edge ([`side_edgeuse_across_end_face_run_on`], which the rail's search follows), whose
///   other end the round leaves on S, so the rail ends on it;
/// - the round meets the seam's line past W between its rails, and F and H run on along it.
///
/// # Errors
/// Those of the topology walks and the tangency tests.
#[allow(clippy::too_many_arguments)] // the round and the corner there
fn run_on_seam(
    k: &Kernel,
    target: &mut Brep,
    at: &EndRound,
    end_face: FaceId,
    side: EdgeuseId,
    far: VertexId,
    tangency_tol_deg: f64,
    tol: f64,
) -> Result<Option<(RunOn, Option<Point3>)>> {
    let (round, [rail_face, _]) = (&at.round, at.faces);
    let Some(foot) =
        side_edgeuse_across_end_face_run_on(k, target, side, far, rail_face, tangency_tol_deg)?
    else {
        return Ok(None);
    };
    let Some(foot_edge) = eu1::edge(target, foot)? else {
        return Ok(None);
    };
    let Some(wall) = eu1::radial(target, foot)?
        .map(|across| eu1::face(target, across))
        .transpose()?
        .flatten()
    else {
        return Ok(None);
    };
    let mut seam = None;
    for e in crate::topology::vertex::edges(target, far, None)? {
        let faces = edge::faces(target, e, None)?;
        if faces.contains(&end_face) && faces.contains(&wall) {
            seam = Some(e);
        }
    }
    let Some(seam) = seam else {
        return Ok(None);
    };
    let Some(Ok(past)) = tangent_leaving(k, target, seam, far)?.map(|t| (-t).unitize()) else {
        return Ok(None);
    };
    // the rail crosses H's foot before that edge ends, so it ends on it
    let foot_end = match edge::start_end_vertices(target, foot_edge)? {
        (Some(a), Some(b)) if a == far && b != far => b,
        (Some(a), Some(b)) if b == far && a != far => a,
        _ => return Ok(None),
    };
    let (from, to) = (target.vertex(far)?.point, target.vertex(foot_end)?.point);
    if !round.leaves(to, at.on_edge, tol) {
        return Ok(None);
    }
    let (Some(inside), Some(outside)) = (
        round.inside_rail(from, at.on_edge),
        round.inside_rail(to, at.on_edge),
    ) else {
        return Ok(None);
    };
    let rail = straight_edge(target, foot_edge, tol)?
        .map(|_| from + (to - from) * (inside / (inside - outside)));
    let Some(split) = round.first_crossing(from, past, tol) else {
        return Ok(None);
    };
    let held = continuation_holds(target, end_face, from, split, tol)?
        && continuation_holds(target, wall, from, split, tol)?;
    let run_on = RunOn {
        seam: SeamEnd {
            vertex: far,
            at: from,
            wall,
            split,
        },
        foot: foot_edge,
    };
    Ok(held.then_some((run_on, rail)))
}

#[cfg(test)]
mod tests {
    use super::{entry, Round};
    use crate::math::{Point3, Vec3};

    /// The round of radius 5 of the edge along x between z = 0 (material below) and y = 0
    /// (material behind, y > 0): its axis runs through (0, 5, -5), its contacts are 5 from the
    /// edge on either face.
    fn round() -> Round {
        Round {
            centre: Point3::new(0.0, 5.0, -5.0),
            axis: Vec3::new(1.0, 0.0, 0.0),
            radius: 5.0,
            contacts: [Point3::new(0.0, 5.0, 0.0), Point3::new(0.0, 0.0, -5.0)],
        }
    }

    #[test]
    fn a_line_down_from_the_strip_meets_the_round_once_between_its_rails() {
        // from (7, 2, 0) straight down: 3 across from the axis, so 4 above it, z = -1
        let at = round()
            .first_crossing(Point3::new(7.0, 2.0, 0.0), Vec3::new(0.0, 0.0, -1.0), 1e-6)
            .unwrap();
        assert!(at.distance(Point3::new(7.0, 2.0, -1.0)) < 1e-14, "{at:?}");
        // slanted along the axis as well (a 3-4-5 slope): the same place of the section
        let at = round()
            .first_crossing(Point3::new(7.0, 2.0, 0.0), Vec3::new(0.6, 0.0, -0.8), 1e-6)
            .unwrap();
        assert!(at.distance(Point3::new(7.75, 2.0, -1.0)) < 1e-14, "{at:?}");
    }

    #[test]
    fn a_line_that_leaves_the_round_or_ends_at_a_rail_has_no_crossing() {
        let (r, from) = (round(), Point3::new(0.0, 2.0, 0.0));
        assert!(r
            .first_crossing(from, Vec3::new(0.0, 0.0, 1.0), 1e-6)
            .is_none());
        assert!(r
            .first_crossing(from, Vec3::new(1.0, 0.0, 0.0), 1e-6)
            .is_none());
        // on the rail itself
        let rail = Point3::new(0.0, 5.0, 0.0);
        assert!(r
            .first_crossing(rail, Vec3::new(0.0, 0.0, -1.0), 1e-6)
            .is_none());
    }

    #[test]
    fn a_line_enters_a_cylinder_at_its_nearer_side_or_not_at_all() {
        let (origin, axis) = (Point3::new(1.0, 2.0, 9.0), Vec3::new(0.0, 0.0, 1.0));
        let along = Vec3::new(1.0, 0.0, 0.0);
        let enters = |y: f64, along| entry([origin, Point3::new(-9.0, y, 0.0)], axis, along, 5.0);
        // 10 in front of the axis: through it at 10 - 5, and 3 beside it at 10 - 4
        assert!((enters(2.0, along).unwrap() - 5.0).abs() < 1e-14);
        assert!((enters(5.0, along).unwrap() - 6.0).abs() < 1e-14);
        // from as far as a coordinate goes with the cylinder's size still in it
        let far = entry([origin, Point3::new(1.0 - 1e9, 2.0, 0.0)], axis, along, 5.0);
        assert!((far.unwrap() - 999_999_995.0).abs() < 1e-6);
        // past it, away from it, and from inside it
        assert!(enters(8.0, along).is_none());
        assert!(enters(2.0, -along).is_none());
        assert!(entry([origin, origin], axis, along, 5.0).is_none());
    }

    #[test]
    fn a_crossing_just_inside_the_rail_of_a_large_round_is_found() {
        let r = 1.0e6;
        let large = Round {
            centre: Point3::new(0.0, r, -r),
            axis: Vec3::new(1.0, 0.0, 0.0),
            radius: r,
            contacts: [Point3::new(0.0, r, 0.0), Point3::new(0.0, 0.0, -r)],
        };
        let at = large
            .first_crossing(
                Point3::new(0.0, r - 1000.0, 0.0),
                Vec3::new(0.0, 0.0, -1.0),
                1e-6,
            )
            .unwrap();
        // 1000 inside: r - sqrt(r^2 - 1000^2) = 0.500000125
        assert!((at.z + 0.500_000_125).abs() < 1e-9, "{at:?}");
        // nothing finite comes of a point that is not
        let nowhere = Point3::new(f64::NAN, 0.0, 0.0);
        assert!(large
            .first_crossing(nowhere, Vec3::new(0.0, 0.0, -1.0), 1e-6)
            .is_none());
        let too_far = Point3::new(0.0, 1.0e200, 0.0);
        assert!(large
            .first_crossing(too_far, Vec3::new(0.0, 0.0, -1.0), 1e-6)
            .is_none());
    }

    #[test]
    fn the_strip_the_round_takes_off_ends_at_its_rail() {
        let (r, edge) = (round(), Point3::new(3.0, 0.0, 0.0));
        assert!(r.takes_off(Point3::new(-9.0, 4.99, 0.0), edge, 1e-6));
        assert!(!r.takes_off(Point3::new(-9.0, 5.0, 0.0), edge, 1e-6));
        assert!(!r.takes_off(Point3::new(-9.0, 5.01, 0.0), edge, 1e-6));
        assert!(r.leaves(Point3::new(-9.0, 5.01, 0.0), edge, 1e-6));
        assert!(!r.leaves(Point3::new(-9.0, 5.0, 0.0), edge, 1e-6));
    }
}
