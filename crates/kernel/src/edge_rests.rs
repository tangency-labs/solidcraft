//! A round that rests on a sharp edge, and the moves of a face that would leave it behind (main's
//! #42589, `solidcore-offset` `offset_faces/edge_rests.rs`).
//!
//! At a wall's foot, on a ledge narrower than the ball, the ball rests on the ledge's far edge
//! instead of the ledge (`scx_blend::on_edge`). Such a round has one tangent neighbour only, the
//! wall, so a face move can't take it off and put it back: scx leaves it where it was, cut or
//! carried, with nothing said (scx PF11200). The ball's place hangs on the wall, the ledge and the
//! face past the edge, so every move of one of them leaves a wrong round. The faces that lie so
//! are found here by their shape: scx makes such a round as a cylinder (along a straight edge) or a
//! torus (round a circle), never as another surface. Whether one is a fillet's, and no arc
//! somebody drew, only the design knows.
//!
//! Nothing here moves or changes a body: the app asks before it calls the kernel's move.

use solidcraft_geom::prelude::*;
use solidcraft_math::det::DetMath as _;
use solidcraft_values::Vec3;

use crate::surface_kind::{FaceSurface, face_surface};
use crate::view::View;
use crate::{Body, Result};

/// The share of an edge's interval its samples lie at.
const SAMPLES: [f64; 3] = [0.25, 0.5, 0.75];

/// How far, in tolerances, a ball's place along one of its round's edges may vary, or a point lie
/// off the edge it rests on.
const ROUGH: f64 = 100.0;

/// The most two faces may turn apart (degrees) and still lie flush, for the floor a ball lies on.
const TANGENCY_DEG: f64 = 2.0;

/// The ball of a round of one radius, by the path its centre runs on.
enum Ball {
    /// Along a line: the round lies on a cylinder.
    Line { origin: Vec3, axis: Vec3, radius: f64 },
    /// About an axis: the round lies on a torus.
    Ring { centre: Vec3, axis: Vec3, major: f64, minor: f64 },
}

impl Ball {
    /// The ball whose round, in a corner (its material outside the ball), face `f` is by its shape.
    fn of(b: &Body, f: usize) -> Result<Option<Self>> {
        let ball = match face_surface(b, f) {
            Some(FaceSurface::Cylinder { origin, axis, radius }) => Self::Line { origin, axis: axis.vec(), radius },
            Some(FaceSurface::Torus { center, axis, major, minor }) if major > 0.0 => Self::Ring { centre: center, axis: axis.vec(), major, minor },
            _ => return Ok(None),
        };
        let at = b.point_inside_face(f)?;
        let Some(normal) = b.face_normal_at(f, at)? else { return Ok(None) };
        Ok((normal.dot(at - ball.centre(at)) < 0.0).then_some(ball))
    }

    /// The ball's centre in the section through `p`.
    fn centre(&self, p: Vec3) -> Vec3 {
        match *self {
            Self::Line { origin, axis, .. } => origin + axis * axis.dot(p - origin),
            Self::Ring { centre, axis, major, .. } => {
                let from = p - centre;
                (from - axis * axis.dot(from)).normalized().map_or(centre, |out| centre + out * major)
            }
        }
    }

    /// Where `p` lies in its section, seen from the ball's centre: one place for all points of a
    /// line the ball runs along.
    fn place(&self, p: Vec3) -> Vec3 {
        let from = p - self.centre(p);
        match *self {
            Self::Line { .. } => from,
            Self::Ring { centre, axis, .. } => {
                let out = (self.centre(p) - centre).normalized();
                Vec3::new(out.map_or(0.0, |out| out.dot(from)), axis.dot(from), 0.0)
            }
        }
    }

    /// Whether the ball lies on the plane through `point` with outward normal `normal`, touching it
    /// all along its way.
    fn sits_on(&self, point: Vec3, normal: Vec3, tol: f64) -> bool {
        let (sin, cos) = TANGENCY_DEG.to_radians().det_sin_cos();
        let (centre, radius, level) = match *self {
            Self::Line { origin, axis, radius } => (origin, radius, normal.dot(axis).abs() <= sin),
            Self::Ring { centre, axis, minor, .. } => (centre, minor, normal.dot(axis).abs() >= cos),
        };
        level && (normal.dot(centre - point) - radius).abs() <= tol + radius * (1.0 - cos)
    }
}

/// How a round rests on an edge.
struct Rest {
    /// Points of the edge.
    edge: [Vec3; 3],
    /// The walls the round is tangent to.
    walls: Vec<usize>,
}

/// The faces of `b` that look like a round resting on a sharp edge and that a move of the faces at
/// `at` leaves behind (#42589): the wall the round is tangent to, the ledge it rests on the edge of,
/// or the face past that edge moves. `motion` is [`crate::transform_face`]'s translation, origin,
/// axis and angle, none for [`crate::offset_faces`]; a face that turns about the edge itself leaves
/// the ball where it was. An arc somebody drew can look the same: only the design knows. With each
/// the moved face that holds the edge, none where the wall the round is tangent to moves: a round
/// that a later cut ended at that face looks the same. None for a mesh.
///
/// # Errors
/// A point on no face; the kernel's failure.
pub fn rounds_left_on_edges(b: &Body, at: &[Vec3], motion: Option<(Vec3, Vec3, Vec3, f64)>) -> Result<Vec<(usize, Option<usize>)>> {
    if b.is_mesh() {
        return Ok(Vec::new());
    }
    let moved = crate::offset_backend::picked(b, at)?;
    let view = b.view()?;
    let (edges, corners) = outline(&view, &moved);
    let mut out = Vec::new();
    for round in (0..view.face_count()).filter(|f| !moved.contains(f)) {
        let (own_edges, own_corners) = outline(&view, &[round]);
        // (a first look: most moves have no round beside them)
        if !own_edges.iter().any(|e| edges.contains(e)) && !own_corners.iter().any(|v| corners.contains(v)) {
            continue;
        }
        let rest = match rest_of(b, &view, round) {
            Ok(Some(rest)) => rest,
            Ok(None) => continue,
            // (one face that can't be read hides no other)
            Err(e) => {
                log::debug!("face {round} is not asked what it rests on: {e}");
                continue;
            }
        };
        for &face in &moved {
            if rest.walls.contains(&face) {
                out.push((round, None));
                continue;
            }
            let (its_edges, its_corners) = outline(&view, &[face]);
            let meets = its_edges.iter().any(|e| own_edges.contains(e)) || its_corners.iter().any(|v| own_corners.contains(v));
            if !meets || !lie_on(b, face, rest.edge)? {
                continue;
            }
            // Where the edge's points were on the face before a move that brought the face to them:
            // on it, the face still holds the edge.
            let still = match motion {
                Some(motion) if moved.len() == 1 => lie_on(b, face, rest.edge.map(|p| moved_back(p, motion)))?,
                _ => false,
            };
            if !still {
                out.push((round, Some(face)));
            }
        }
    }
    Ok(out)
}

/// The edges of `faces`, and their vertices.
fn outline(view: &View<'_>, faces: &[usize]) -> (Vec<usize>, Vec<usize>) {
    let edges: Vec<usize> = faces.iter().flat_map(|&f| view.uses(f)).map(|(e, _)| e).collect();
    let corners = edges.iter().filter_map(|&e| view.ends(e)).flatten().collect();
    (edges, corners)
}

/// `p` before the motion that turns by `angle` about `axis` through `origin` and then moves by
/// `translate`.
fn moved_back(p: Vec3, (translate, origin, axis, angle): (Vec3, Vec3, Vec3, f64)) -> Vec3 {
    let from = p - translate - origin;
    let Some(axis) = axis.normalized().filter(|_| angle != 0.0) else { return p - translate };
    let (sin, cos) = (-angle).det_sin_cos();
    origin + from * cos + axis.cross(from) * sin + axis * (axis.dot(from) * (1.0 - cos))
}

/// How `round` rests on an edge; `None` for a face that does not.
fn rest_of(b: &Body, view: &View<'_>, round: usize) -> Result<Option<Rest>> {
    let Some(ball) = Ball::of(b, round)? else { return Ok(None) };
    let (brep, tol) = (b.scx()?, b.tolerance());
    let (mut walls, mut edge) = (Vec::new(), None);
    for (e, _) in view.uses(round) {
        let Some(other) = view.edge_faces(e).into_iter().find(|&f| f != round) else { continue };
        let Some((curve, [a, z])) = view.edge_curve(e) else { continue };
        let at = SAMPLES.map(|t| {
            let p = curve.point(a + (z - a) * t);
            Vec3::new(p.x, p.y, p.z)
        });
        let [first, rest @ ..] = at.map(|p| ball.place(p));
        if rest.iter().any(|&p| (p - first).len() > ROUGH * tol) {
            // (where the round ends)
            continue;
        }
        if crate::smooth_edges::tangent_join(brep, b.edge_id(e)?) {
            walls.push(other);
        } else {
            edge = Some(at);
        }
    }
    let Some(edge) = edge.filter(|_| !walls.is_empty()) else { return Ok(None) };
    // (a round that lies on a floor and was cut off beside it, by a slot say, rests on no edge)
    let plane = |f: usize| match face_surface(b, f) {
        Some(FaceSurface::Plane { normal, point }) => Some((point, normal.vec())),
        _ => None,
    };
    let own: Vec<(Vec3, Vec3)> = walls.iter().filter_map(|&w| plane(w)).collect();
    for (point, normal) in (0..view.face_count()).filter_map(plane) {
        let walls_own = own.iter().any(|&(at, n)| n.dot(normal) > 0.0 && n.dot(point - at).abs() <= tol);
        if !walls_own && ball.sits_on(point, normal, tol) {
            return Ok(None);
        }
    }
    Ok(Some(Rest { edge, walls }))
}

/// Whether every one of `points` lies on the surface of face `face`, past its trims too.
fn lie_on(b: &Body, face: usize, points: [Vec3; 3]) -> Result<bool> {
    let tol = b.tolerance();
    if let Some(FaceSurface::Plane { normal, point }) = face_surface(b, face) {
        return Ok(points.iter().all(|&p| normal.vec().dot(p - point).abs() <= tol));
    }
    let feet = crate::query::face_surface_points(b, face, &points.map(|p| [p.x, p.y, p.z])).map_err(|e| crate::KernelError::Failed(e.to_string()))?;
    Ok(feet.iter().zip(points).all(|(foot, p)| foot.is_some_and(|foot| Vec3::from(foot).dist(p) <= tol)))
}

#[cfg(test)]
#[path = "edge_rests_tests.rs"]
mod tests;
