//! (not in the fork, tangency-labs/solidcraft#42589) A round that rests on a sharp edge.
//!
//! At a wall's foot, on a ledge narrower than the ball, the ball rests on the ledge's edge
//! instead of the ledge (`blend::edge_support`). Such a round has one tangent neighbour only, the
//! wall, so it is no blend that a face move takes off and puts back: the wall, the ledge or the
//! face past its edge moved, and the round stayed where it was, or was cut or carried on, with
//! nothing said. The ball's place hangs on all three faces, so every such move leaves a wrong
//! round. The faces that lie so are found here; whether one is a fillet's, and no arc somebody
//! drew, is the caller's to know: a straight round is stored as its cylinder, with no definition.

use super::{
    edge, end_vertices, face_across, face_edges, outward_normal, Stretch, TANGENCY_TOL_DEG,
};
use crate::error::Result;
use crate::geom::vector3d::Vec3;
use crate::kernel::Kernel;
use crate::math::{det, Point3};
use crate::nurbs::knots::Side;
use crate::offset::offset_executive::consumed;
use crate::surface::implicit::Implicit;
use crate::surface::recognise::analytic_of;
use crate::surface::surface::p2::SurfaceKind;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::Surface;
use crate::topology::brep::p1::faces as all_faces;
use crate::topology::{Brep, EdgeId, FaceId};
use std::collections::BTreeSet;

/// The share of a parameter's range its samples lie at.
const SAMPLES: [f64; 3] = [0.25, 0.5, 0.75];

/// The slope up to which a fitted cone counts as a cylinder. Whether the round's edges run along
/// its axis is measured on them afterwards.
const NEARLY_STRAIGHT: f64 = 1e-4;

/// How far, in tolerances, a round stored as a spline may stray from the cylinder or torus it stands
/// for, and a place along one of its edges may vary. A blend's spline is only close to the true
/// round; that the face is a fillet's is known from elsewhere.
const ROUGH: f64 = 100.0;

/// A point of a face and the normal there.
type Touch = (Point3, Vec3);

/// The ball of a round of one radius, by the path its centre runs on.
enum Ball {
    /// Along a line: the round lies on a cylinder.
    Line {
        origin: Vec3,
        axis: Vec3,
        radius: f64,
    },
    /// About an axis: the round lies on a torus.
    Ring {
        centre: Vec3,
        axis: Vec3,
        major: f64,
        minor: f64,
    },
}

impl Ball {
    /// The ball whose round, on a concave edge, face `f` is by its shape.
    fn of(k: &Kernel, b: &Brep, f: FaceId, tol: f64) -> Result<Option<Self>> {
        let Some(surface) = b.face(f)?.surface.as_ref() else {
            return Ok(None);
        };
        // (some fillets are stored as a spline that is only close to a cylinder)
        let ball = match analytic_of(k, surface, ROUGH * tol)?.map(|found| found.implicit) {
            Some(Implicit::Cone {
                origin,
                axis,
                radius,
                tan_angle,
            }) if tan_angle.abs() <= NEARLY_STRAIGHT => Self::Line {
                origin,
                axis,
                radius,
            },
            Some(Implicit::Torus {
                centre,
                axis,
                major,
                minor,
            }) => Self::Ring {
                centre,
                axis,
                major,
                minor,
            },
            // (whether a spline is recognised can hang on its last digits)
            _ => match Self::rolling(k, b, f, surface, ROUGH * tol)? {
                Some(ball) => ball,
                None => return Ok(None),
            },
        };
        let Some((at, normal)) = outward_normal(k, b, f)? else {
            return Ok(None);
        };
        Ok((normal.dot(at - ball.centre(at)) < 0.0).then_some(ball))
    }

    /// The ball that runs along a line and leaves face `f`, by points of it and its normals there:
    /// one radius takes them all back to one line, within `tol`.
    fn rolling(
        k: &Kernel,
        b: &Brep,
        f: FaceId,
        surface: &Surface,
        tol: f64,
    ) -> Result<Option<Self>> {
        let domain = b.face(f)?.uv_domain;
        let mut seen: Vec<Touch> = Vec::new();
        for u in SAMPLES {
            for v in SAMPLES {
                let uv = domain.evaluate(u, v);
                let normal = match surface.evaluate_normal(k, uv, Side::Left, Side::Left) {
                    Ok(normal) => normal,
                    Err(e) if e.is_unported_or_cancelled() => return Err(e),
                    Err(_) => return Ok(None),
                };
                seen.push((surface.evaluate_point(k, uv)?, normal));
            }
        }
        // the two that turn farthest from each other
        let mut widest: Option<(f64, Touch, Touch)> = None;
        for (i, &one) in seen.iter().enumerate() {
            for &other in seen.iter().skip(i + 1) {
                let turn = one.1.cross(other.1).length();
                if widest.is_none_or(|(most, ..)| turn > most) {
                    widest = Some((turn, one, other));
                }
            }
        }
        let Some((turn, (p, n), (q, m))) = widest else {
            return Ok(None);
        };
        if turn <= NEARLY_STRAIGHT {
            return Ok(None);
        }
        let axis = n.cross(m).unitize()?;
        let across = |v: Vec3| v - axis * axis.dot(v);
        let between = m - n;
        let signed = across(q - p).dot(between) / between.dot(between);
        let origin = p - n * signed;
        let one_line = seen
            .iter()
            .all(|&(p, n)| across(p - n * signed - origin).length() <= tol);
        Ok(one_line.then_some(Self::Line {
            origin,
            axis,
            radius: signed.abs(),
        }))
    }

    /// The ball's centre in the section through `p`.
    fn centre(&self, p: Point3) -> Point3 {
        match self {
            Self::Line { origin, axis, .. } => *origin + *axis * axis.dot(p - *origin),
            Self::Ring {
                centre,
                axis,
                major,
                ..
            } => {
                let from = p - *centre;
                let out = (from - *axis * axis.dot(from)).unitize();
                out.map_or(*centre, |out| *centre + out * *major)
            }
        }
    }

    /// Where `p` lies in its section, seen from the ball's centre: one place for all points of
    /// a line the ball runs along.
    fn place(&self, p: Point3) -> Vec3 {
        let from = p - self.centre(p);
        match self {
            Self::Line { .. } => from,
            Self::Ring { centre, axis, .. } => {
                let out = self.centre(p) - *centre;
                Vec3::new(
                    out.unitize().map_or(0.0, |out| out.dot(from)),
                    axis.dot(from),
                    0.0,
                )
            }
        }
    }

    /// Whether the ball lies on `plane`, touching it all along its way.
    fn sits_on(&self, plane: &consumed::Plane, tol: f64) -> bool {
        let limit = TANGENCY_TOL_DEG * (crate::math::PI / 180.0);
        let (centre, radius, level) = match self {
            Self::Line {
                origin,
                axis,
                radius,
            } => (
                *origin,
                *radius,
                plane.normal.dot(*axis).abs() <= det::sin(limit),
            ),
            Self::Ring {
                centre,
                axis,
                minor,
                ..
            } => (
                *centre,
                *minor,
                plane.normal.dot(*axis).abs() >= det::cos(limit),
            ),
        };
        let apart = plane.normal.dot(centre - plane.origin) - radius;
        level && apart.abs() <= tol + radius * (1.0 - det::cos(limit))
    }
}

/// The places of `e` its samples lie at.
fn samples_of(k: &Kernel, b: &Brep, e: EdgeId) -> Result<[Point3; 3]> {
    let stretch = Stretch::of(b, e)?;
    let mut out = [Point3::new(0.0, 0.0, 0.0); 3];
    for (slot, t) in out.iter_mut().zip(SAMPLES) {
        *slot = stretch.curve.evaluate_point(k, stretch.over.evaluate(t))?;
    }
    Ok(out)
}

/// The faces of `b`, none of `faces`, that share an edge or a vertex with one of `faces` and may be
/// a round that rests on an edge: a face with a round's definition, or a concave one on a cylinder
/// or a torus. A first look, which changes nothing: most moves have none.
///
/// # Errors
///
/// Those of the topology queries and the evaluations.
pub fn may_rest_on_edges(k: &Kernel, b: &Brep, faces: &[FaceId]) -> Result<Vec<FaceId>> {
    let tol: f64 = b.tolerance();
    let mut corners = BTreeSet::new();
    let mut edges = BTreeSet::new();
    for &moved in faces {
        for e in face_edges(b, moved)? {
            edges.insert(e);
            corners.extend(end_vertices(b, e)?);
        }
    }
    let mut out = Vec::new();
    for f in all_faces(b, None)? {
        if faces.contains(&f) {
            continue;
        }
        let mut meets = false;
        for e in face_edges(b, f)? {
            meets |= edges.contains(&e) || end_vertices(b, e)?.iter().any(|v| corners.contains(v));
        }
        if meets && (defined_round(b, f)? || Ball::of(k, b, f, tol)?.is_some()) {
            out.push(f);
        }
    }
    Ok(out)
}

/// Whether face `f` has a round's own definition.
/// (A chamfer's section is of order 0; a corner's ball rolls on nothing.)
fn defined_round(b: &Brep, f: FaceId) -> Result<bool> {
    let surface = crate::topology::face::p2::surface(b, f)?;
    Ok(surface
        .and_then(Surface::procedural_blend)
        .is_some_and(|blend| blend.corner().is_none() && blend.order() > 0))
}

/// Which of `rounds`, that rest on a sharp edge, one of `faces` leaves behind when it moves: the
/// wall the round is tangent to, the face past the edge, or the ledge the edge ends, where the
/// round covers the ledge beside it. `onto` is the surface the faces move onto, where that is known:
/// a face that turns about the edge itself leaves the ball where it was.
///
/// With each round the moved face that holds the edge, none where the wall moves. A round that was
/// cut off at that face later looks the same, and only such a face may still move beside it.
///
/// # Errors
///
/// Those of the topology queries, the evaluations and the drops.
pub fn rounds_left_on_edges(
    k: &Kernel,
    b: &mut Brep,
    rounds: &[FaceId],
    faces: &[FaceId],
    onto: Option<&Surface>,
) -> Result<Vec<(FaceId, Option<FaceId>)>> {
    let tol: f64 = b.tolerance();
    let mut out = Vec::new();
    for &round in rounds {
        if let Some(rest) = rest_of(k, b, round, tol)? {
            let left = hangs_on(k, b, round, &rest, faces, onto, tol)?;
            out.extend(left.into_iter().map(|by| (round, by)));
        }
    }
    Ok(out)
}

/// How a round rests on an edge.
struct Rest {
    /// Points of the edge.
    edge: [Point3; 3],
    /// The walls the round is tangent to.
    walls: Vec<FaceId>,
}

/// Those of `faces` whose move takes the place of the ball of `round`, at rest as `rest` says: none
/// for a wall, the face itself where it holds the edge.
fn hangs_on(
    k: &Kernel,
    b: &Brep,
    round: FaceId,
    rest: &Rest,
    faces: &[FaceId],
    onto: Option<&Surface>,
    tol: f64,
) -> Result<Vec<Option<FaceId>>> {
    let mut by = Vec::new();
    let around = face_edges(b, round)?;
    let mut corners = Vec::new();
    for &e in &around {
        corners.extend(end_vertices(b, e)?);
    }
    for &moved in faces {
        if rest.walls.contains(&moved) {
            by.push(None);
            continue;
        }
        let mut meets = false;
        for e in face_edges(b, moved)? {
            meets |= around.contains(&e) || end_vertices(b, e)?.iter().any(|v| corners.contains(v));
        }
        if !meets {
            continue;
        }
        let holds = match crate::topology::face::p2::surface(b, moved)? {
            Some(surface) => lies_on(k, &rest.edge, surface, tol)?,
            None => false,
        };
        let still = match onto {
            Some(surface) => lies_on(k, &rest.edge, surface, tol)?,
            None => false,
        };
        if holds && !still {
            by.push(Some(moved));
        }
    }
    Ok(by)
}

/// How `round` rests on an edge; `None` for a face that does not.
fn rest_of(k: &Kernel, b: &mut Brep, round: FaceId, tol: f64) -> Result<Option<Rest>> {
    if defined_round(b, round)? {
        let Some(edge) = defined_rest(k, b, round, tol)? else {
            return Ok(None);
        };
        let mut walls = Vec::new();
        for e in face_edges(b, round)? {
            if edge::is_tangent_edge(k, b, e, TANGENCY_TOL_DEG, false)? {
                walls.extend(face_across(b, e, round)?);
            }
        }
        return Ok(Some(Rest { edge, walls }));
    }
    let Some(ball) = Ball::of(k, b, round, tol)? else {
        return Ok(None);
    };
    let (mut walls, mut edge) = (Vec::new(), None);
    for e in face_edges(b, round)? {
        let Some(other) = face_across(b, e, round)? else {
            continue;
        };
        let at = samples_of(k, b, e)?;
        let [first, rest @ ..] = at.map(|p| ball.place(p));
        if rest.iter().any(|&p| (p - first).length() > ROUGH * tol) {
            // (where the round ends)
            continue;
        }
        if edge::is_tangent_edge(k, b, e, TANGENCY_TOL_DEG, false)? {
            walls.push(other);
        } else {
            edge = Some(at);
        }
    }
    let Some(edge) = edge.filter(|_| !walls.is_empty()) else {
        return Ok(None);
    };
    // (a round that lies on a floor and was cut off beside it, by a slot say, rests on no edge)
    let mut own = Vec::new();
    for &wall in &walls {
        own.extend(consumed::plane(b, wall)?);
    }
    for f in all_faces(b, None)? {
        if let Some(plane) = consumed::plane(b, f)? {
            let walls_own = own.iter().any(|p| {
                p.normal.dot(plane.normal) > 0.0
                    && p.normal.dot(plane.origin - p.origin).abs() <= tol
            });
            if !walls_own && ball.sits_on(&plane, tol) {
                return Ok(None);
            }
        }
    }
    Ok(Some(Rest { edge, walls }))
}

/// Points of the edge that `round` rests on by its own definition. The support a ball rests on is
/// the edge's pipe moved in by the ball's radius (`EdgeSupport`), so every section of it is one
/// point.
fn defined_rest(k: &Kernel, b: &Brep, round: FaceId, tol: f64) -> Result<Option<[Point3; 3]>> {
    let Some(blend) =
        crate::topology::face::p2::surface(b, round)?.and_then(Surface::procedural_blend)
    else {
        return Ok(None);
    };
    for i in 0..2 {
        if let Some(support) = blend.support(i) {
            if let Some(edge) = collapsed(k, support, tol)? {
                return Ok(Some(edge));
            }
        }
    }
    Ok(None)
}

/// Three points of the curve `surface` has shrunk to, or `None` where it is a surface.
fn collapsed(k: &Kernel, surface: &Surface, tol: f64) -> Result<Option<[Point3; 3]>> {
    let domain = surface.natural_uv_domain_with_nurb(k)?;
    let point = |s: f64, t: f64, across_u: bool| {
        let (u, v) = if across_u { (s, t) } else { (t, s) };
        surface.evaluate_point(k, domain.evaluate(u, v))
    };
    for across_u in [true, false] {
        let mut along = [Point3::new(0.0, 0.0, 0.0); 3];
        let mut one = true;
        for (slot, t) in along.iter_mut().zip(SAMPLES) {
            let middle = point(0.5, t, across_u)?;
            for s in [0.0, 0.25, 0.75, 1.0] {
                one &= (point(s, t, across_u)? - middle).length() <= tol;
            }
            *slot = middle;
        }
        let [a, _, c] = along;
        if one && (c - a).length() > tol {
            return Ok(Some(along));
        }
    }
    Ok(None)
}

/// Whether every one of `points` lies on `surface`.
fn lies_on(k: &Kernel, points: &[Point3], surface: &Surface, tol: f64) -> Result<bool> {
    // (a plane has no end: its trimmed domain can stop short of the edge's support)
    if let SurfaceKind::Plane(plane) = surface.kind() {
        let normal = plane.evaluate_normal().unitize()?;
        let origin = plane.position().origin();
        return Ok(points.iter().all(|&p| normal.dot(p - origin).abs() <= tol));
    }
    let domain = surface.natural_uv_domain_with_nurb(k)?;
    for &p in points {
        let foot = surface.drop_point::<NoObject>(k, p, &domain, &DropPointOptions::default())?;
        if !foot.success || foot.gap > tol {
            return Ok(false);
        }
    }
    Ok(true)
}
