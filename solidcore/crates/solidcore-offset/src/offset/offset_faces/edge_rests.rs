//! (not in the fork, tangency-labs/solidcraft#42589) A round that rests on a sharp edge.
//!
//! At a wall's foot, on a ledge narrower than the ball, the ball rests on the ledge's edge
//! instead of the ledge (`blend::edge_support`). Such a round has one tangent neighbour only, the
//! wall, so it is no blend that a face move takes off and puts back: the wall, the ledge or the
//! face past its edge moved, and the round stayed where it was, or was cut or carried on, with
//! nothing said. Discovery names those dependencies; the caller identifies the fillets and
//! surviving pieces of their original ledges. Straight rounds follow parallel wall moves or
//! edges sliding in a known ledge plane, each made again as the cylinder of its radius and moved
//! with the faces. Unsupported contacts keep the refusal. A drawn arc has no fillet ownership.

use super::{
    edge, end_vertices, face_across, face_edges, outward_normal, Stretch, TANGENCY_TOL_DEG,
};
use crate::blend::fillet_section::station::as_b_spline;
use crate::error::{Result, SolidError};
use crate::geom::extent2d::Extent2d;
use crate::geom::vector3d::Vec3;
use crate::kernel::Kernel;
use crate::math::{det, Point3};
use crate::nurbs::b_spline_surface::{BSplineSurface, SurfParamType};
use crate::nurbs::knots::Side;
use crate::offset::offset_executive::consumed;
use crate::surface::implicit::Implicit;
use crate::surface::recognise::analytic_of;
use crate::surface::surface::p2::SurfaceKind;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::surface::surface::Surface;
use crate::topology::brep::p1::faces as all_faces;
use crate::topology::face::p1::certified_uv_trim_domain;
use crate::topology::face::p2::uv_domain;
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

/// The fewest steps each way at which a moved round's surface is measured against its cylinder.
const LEAST_STEPS: usize = 12;

/// A round a move leaves behind, the moved face that holds its edge, and the face past the edge.
pub type LeftOnEdge = (FaceId, Option<FaceId>, Option<FaceId>);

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
/// With each round the moved face that holds the edge, none where the wall moves, and the face past
/// the edge, where there is one. A round that was cut off at that face later looks the same, and
/// only such a face may still move beside it.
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
) -> Result<Vec<LeftOnEdge>> {
    let tol: f64 = b.tolerance();
    let mut out = Vec::new();
    for &round in rounds {
        if let Some(rest) = rest_of(k, b, round, tol)? {
            let left = hangs_on(k, b, round, &rest, faces, onto, tol)?;
            let past = match rest.rim {
                Some(rim) => face_across(b, rim, round)?,
                None => None,
            };
            out.extend(left.into_iter().map(|by| (round, by, past)));
        }
    }
    Ok(out)
}

/// How a round rests on an edge.
struct Rest {
    /// The actual sharp rail, where it is present in the topology.
    rim: Option<EdgeId>,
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
        let [start, _, end] = edge;
        let along = (end - start).unitize()?;
        let (mut walls, mut rim) = (Vec::new(), None);
        for e in face_edges(b, round)? {
            if edge::is_tangent_edge(k, b, e, TANGENCY_TOL_DEG, false)? {
                walls.extend(face_across(b, e, round)?);
            } else if samples_of(k, b, e)?
                .iter()
                .all(|&p| (p - start).cross(along).length() <= ROUGH * tol)
            {
                rim = Some(e);
            }
        }
        return Ok(Some(Rest { rim, edge, walls }));
    }
    let Some(ball) = Ball::of(k, b, round, tol)? else {
        return Ok(None);
    };
    let (mut walls, mut edge, mut rim) = (Vec::new(), None, None);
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
            rim = Some(e);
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
    Ok(Some(Rest { rim, edge, walls }))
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

const FOLLOW: &str = "offset::offset_faces::edge_rests::follow";

fn cannot_follow() -> SolidError {
    SolidError::invalid_input(
        FOLLOW,
        "the fillet beside this face rests on an edge, so it cannot follow the face",
    )
}

/// Moves faces and the named fillets that rest on edges together. The caller supplies only
/// fillet ownership and surviving faces named as its original supports, where known. A wall
/// move needs no ledge: the fixed edge and the wall determine its ball. A moving edge needs
/// that ledge; its plane is never inferred from the missing face below the round.
///
/// The circular section generator builds the round between the ball's wall contact and the
/// edge. The ordinary face-move executive retrims all the new surfaces in one transaction,
/// including any ordinary blends beside them. No sharp foot is restored or invented.
///
/// # Errors
/// Unsupported supports, a strip outside `0 < s < r`, a failed move or a failed exact support
/// check. Cancellation is propagated. Every failure leaves the input untouched.
pub fn move_with_edge_rounds(
    k: &mut Kernel,
    b: &mut Brep,
    faces: &[FaceId],
    distance: f64,
    motion: Option<&crate::topology::brep::local_operation::FaceMotion>,
    rounds: &[(FaceId, Vec<FaceId>)],
) -> Result<()> {
    use crate::topology::brep::local_operation::{transformed_face_surface, FaceMotion};
    b.with_rollback(
        |b| {
            let mut moved = faces.to_vec();
            let mut surfaces = Vec::new();
            for &face in faces {
                k.check_cancelled(FOLLOW)?;
                let offset;
                let motion = match motion {
                    Some(motion) => motion,
                    None => {
                        let plane = consumed::plane(b, face)?.ok_or_else(cannot_follow)?;
                        offset =
                            FaceMotion::new(plane.normal * distance, Point3::ZERO, Vec3::Z, 0.0)?;
                        &offset
                    }
                };
                let onto =
                    transformed_face_surface(k, b, face, motion)?.ok_or_else(cannot_follow)?;
                surfaces.push(onto.surface);
            }
            let mut checks = Vec::new();
            for (round, ledges) in rounds {
                let round = *round;
                if moved.contains(&round) {
                    return Err(cannot_follow());
                }
                let (surface, check) = rebuilt(k, b, round, ledges, faces, &surfaces)?;
                moved.push(round);
                surfaces.push(surface);
                checks.push(check);
            }
            super::OffsetFacesExecutive::new().move_onto(k, b, &moved, surfaces)?;
            let mut held = Vec::new();
            for check in checks {
                let round = check.found(k, b, &held)?;
                held.push(round);
            }
            Ok(())
        },
        Result::is_ok,
    )
}

/// The exact cylinder and its two contacts that the move must leave on one face. The move numbers
/// the faces of its result afresh, so the round is known by these and not by its old number.
struct Contacts {
    centre: Point3,
    axis: Vec3,
    /// The wall's outward normal.
    normal: Vec3,
    radius: f64,
    edge: Point3,
}

impl Contacts {
    /// The face of `b`, none of `held`, that is the round.
    ///
    /// # Errors
    /// [`cannot_follow`] where no face is. Cancellation is propagated.
    fn found(&self, k: &Kernel, b: &Brep, held: &[FaceId]) -> Result<FaceId> {
        for face in all_faces(b, None)? {
            k.check_cancelled(FOLLOW)?;
            if held.contains(&face) {
                continue;
            }
            match self.held_by(k, b, face) {
                Ok(true) => return Ok(face),
                Err(e) if e.is_unported_or_cancelled() => return Err(e),
                // (a face whose surface or edges cannot be read this way is another one)
                Ok(false) | Err(_) => {}
            }
        }
        Err(cannot_follow())
    }

    /// Whether `face` lies on the cylinder and has a straight rail on each contact, that on the
    /// wall shared with the plane the cylinder is tangent to. Only the part of its surface that
    /// the face covers is read: the move carries a surface on past its face, and past the rails
    /// of a round it may carry it on straight, off the cylinder.
    fn held_by(&self, k: &Kernel, b: &Brep, face: FaceId) -> Result<bool> {
        let tol = b.tolerance();
        let Some(surface) = b.face(face)?.surface.as_ref() else {
            return Ok(false);
        };
        if matches!(surface.kind(), SurfaceKind::Plane(_)) {
            return Ok(false);
        }
        let covered = match certified_uv_trim_domain(k, b, face)? {
            Some(domain) => domain,
            None => uv_domain(b, face)?,
        };
        // One point first: most faces are not even near the cylinder.
        let p = surface.evaluate_point(k, covered.evaluate(0.5, 0.5))?;
        if ((p - self.centre).cross(self.axis).length() - self.radius).abs() > tol {
            return Ok(false);
        }
        let Some(form) = as_b_spline(k, surface)? else {
            return Ok(false);
        };
        // The surface was proved to be the cylinder before the move; this only finds it again, so
        // within the tolerance is enough. It is measured against the known cylinder: a shape fitted
        // to a short strip has an axis that rounding decides.
        let (axis, radius) = (self.axis, self.radius);
        if !self.covers(&form, &covered, tol)?
            || ((self.edge - self.centre).cross(axis).length() - radius).abs() > tol
        {
            return Ok(false);
        }
        let contact = self.centre - self.normal * radius;
        let (mut touches_wall, mut through_edge) = (false, false);
        for e in face_edges(b, face)? {
            let samples = samples_of(k, b, e)?;
            let along = |line: Point3| {
                samples
                    .iter()
                    .all(|&p| (p - line).cross(axis).length() <= tol)
            };
            let on_edge = along(self.edge);
            if !on_edge && !along(contact) {
                continue;
            }
            let line = if on_edge { self.edge } else { contact };
            let (a, z, _) = straight(k, &Stretch::of(b, e)?, tol)?;
            if [a, z]
                .iter()
                .any(|&p| (p - line).cross(axis).length() > tol)
            {
                return Ok(false);
            }
            if on_edge {
                through_edge = true;
                continue;
            }
            let Some(across) = face_across(b, e, face)? else {
                return Ok(false);
            };
            touches_wall |= consumed::plane(b, across)?.is_some_and(|wall| {
                (wall.normal.dot(self.centre - wall.origin) - radius).abs() <= tol
                    && wall.normal.dot(axis).abs() * radius <= tol
            });
        }
        Ok(touches_wall && through_edge)
    }

    /// Whether the part of `form` over `domain` lies within `tol` of the cylinder, on a grid of at
    /// least four samples per control point each way.
    fn covers(&self, form: &BSplineSurface, domain: &Extent2d, tol: f64) -> Result<bool> {
        let steps = |dir| (4 * form.number_control_points(dir)).max(LEAST_STEPS);
        let (across, along) = (steps(SurfParamType::U), steps(SurfParamType::V));
        for i in 0..=across {
            for j in 0..=along {
                let (u, v) = (i as f64 / across as f64, j as f64 / along as f64);
                let p = form.evaluate_point(domain.evaluate(u, v))?;
                let off = ((p - self.centre).cross(self.axis).length() - self.radius).abs();
                if !off.is_finite() || off > tol {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }
}

fn exact_cylinder(k: &Kernel, surface: &Surface, tol: f64) -> Result<(Point3, Vec3, f64)> {
    let found = analytic_of(k, surface, tol)?
        .filter(|found| found.exact)
        .ok_or_else(cannot_follow)?;
    cylinder_in(&found.implicit).ok_or_else(cannot_follow)
}

/// The origin, axis and radius of the cylinder `shape` is.
fn cylinder_in(shape: &Implicit) -> Option<(Point3, Vec3, f64)> {
    match *shape {
        Implicit::Cone {
            origin,
            axis,
            radius,
            tan_angle,
        } if tan_angle == 0.0 && radius.is_finite() && radius > 0.0 => Some((origin, axis, radius)),
        _ => None,
    }
}

/// A straight rail proved by its rational control hull, rather than a few collinear samples.
fn straight(k: &Kernel, stretch: &Stretch, tol: f64) -> Result<(Point3, Point3, Vec3)> {
    let a = stretch.curve.evaluate_point(k, stretch.over.min())?;
    let z = stretch.curve.evaluate_point(k, stretch.over.max())?;
    let axis = (z - a).unitize()?;
    let net = stretch.curve.bspline_part(k)?.ok_or_else(cannot_follow)?;
    let data = net.canonical()?;
    if data.control_points.is_empty()
        || data.weights.iter().any(|&w| !w.is_finite() || w <= 0.0)
        || data
            .control_points
            .iter()
            .any(|&p| (p - a).cross(axis).length() > tol)
    {
        return Err(cannot_follow());
    }
    Ok((a, z, axis))
}

/// A parallel plane replacement, preserving the old outward sense.
fn plane_onto(
    b: &Brep,
    face: FaceId,
    faces: &[FaceId],
    surfaces: &[Surface],
) -> Result<consumed::Plane> {
    let mut plane = consumed::plane(b, face)?.ok_or_else(cannot_follow)?;
    if let Some(i) = faces.iter().position(|&f| f == face) {
        let Some(SurfaceKind::Plane(onto)) = surfaces.get(i).map(Surface::kind) else {
            return Err(cannot_follow());
        };
        let normal = onto.evaluate_normal().unitize()?;
        // A tilted wall needs a varying section, not this cylinder construction.
        if plane.normal.cross(normal).length() > crate::math::EFF_ZERO {
            return Err(cannot_follow());
        }
        plane.origin = onto.position().origin();
    }
    Ok(plane)
}

/// How the parameters of a round between a wall and an edge run.
#[derive(Clone, Copy)]
struct Lay {
    /// `u` runs along the axis and `v` across the round, not the other way about.
    along_u: bool,
    /// The parameter along the axis grows with it.
    with_axis: bool,
    /// The parameter across grows from the wall to the edge.
    off_wall: bool,
}

impl Lay {
    /// That of `surface`, a cylinder about `axis` beside a wall of the outward `normal`. From the
    /// wall to an edge less than a radius off it, a round only ever moves away from the wall.
    fn of(k: &Kernel, surface: &Surface, axis: Vec3, normal: Vec3) -> Result<Self> {
        let domain = surface.natural_uv_domain_with_nurb(k)?;
        let at = |u: f64, v: f64| surface.evaluate_point(k, domain.evaluate(u, v));
        let from = at(0.25, 0.25)?;
        let (by_u, by_v) = (at(0.75, 0.25)? - from, at(0.25, 0.75)? - from);
        let along_u = by_u.dot(axis).abs() > by_v.dot(axis).abs();
        let (along, across) = if along_u { (by_u, by_v) } else { (by_v, by_u) };
        Ok(Self {
            along_u,
            with_axis: along.dot(axis) > 0.0,
            off_wall: across.dot(normal) > 0.0,
        })
    }
}

fn rebuilt(
    k: &Kernel,
    b: &mut Brep,
    round: FaceId,
    ledges: &[FaceId],
    faces: &[FaceId],
    surfaces: &[Surface],
) -> Result<(Surface, Contacts)> {
    use crate::geom::axis2_placement::Axis2Placement;
    use crate::nurbs::b_spline_surface::SurfParamType;
    use crate::surface::cone::p1::Cone;
    let tol = b.tolerance();
    let rest = rest_of(k, b, round, tol)?.ok_or_else(cannot_follow)?;
    let [wall] = rest.walls.as_slice() else {
        return Err(cannot_follow());
    };
    let old = b.face(round)?.surface.as_ref().ok_or_else(cannot_follow)?;
    let (origin, cylinder_axis, radius) = exact_cylinder(k, old, tol)?;
    let rim = Stretch::of(b, rest.rim.ok_or_else(cannot_follow)?)?;
    let (mut a, mut z, axis) = straight(k, &rim, tol)?;
    if axis.cross(cylinder_axis).length() * radius > tol {
        return Err(cannot_follow());
    }
    let wall_plane = plane_onto(b, *wall, faces, surfaces)?;
    let n = wall_plane.normal;
    if axis.dot(n).abs() > crate::math::EFF_ZERO {
        return Err(cannot_follow());
    }
    let old_centre = origin + cylinder_axis * cylinder_axis.dot(a - origin);
    let from = old_centre - a;
    let up = (from - n * from.dot(n)).unitize()?;
    let old_lay = Lay::of(k, old, axis, n)?;
    let old_domain = match certified_uv_trim_domain(k, b, round)? {
        Some(domain) => domain,
        None => uv_domain(b, round)?,
    };
    let hangs = hangs_on(k, b, round, &rest, faces, None, tol)?;
    if hangs.is_empty() {
        return Err(cannot_follow());
    }
    for moved in hangs.into_iter().flatten() {
        let mut floor = None;
        for &ledge in ledges {
            if let Some(plane) = consumed::plane(b, ledge)? {
                if plane.normal.cross(up).length() <= crate::math::EFF_ZERO
                    && plane.normal.dot(a - plane.origin).abs() <= tol
                    && plane.normal.dot(z - plane.origin).abs() <= tol
                {
                    floor = Some(plane);
                    break;
                }
            }
        }
        let floor = floor.ok_or_else(cannot_follow)?;
        let past = plane_onto(b, moved, faces, surfaces)?;
        // The edge must slide along the known ledge and stay parallel to its original line.
        let dir = floor.normal.cross(axis).unitize()?;
        let denominator = past.normal.dot(dir);
        if denominator.abs() <= crate::math::EFF_ZERO {
            return Err(cannot_follow());
        }
        let shift = dir * (past.normal.dot(past.origin - a) / denominator);
        a += shift;
        z += shift;
    }
    let strip = n.dot(a - wall_plane.origin);
    if !(strip > tol && strip < radius - tol) {
        return Err(cannot_follow());
    }
    // C is on the wall's radius-offset plane and on the edge's radius pipe. The old ball
    // chooses the side of the pipe; no ledge is needed to determine it for a wall move.
    let across = radius - strip;
    let height = (strip * (2.0 * radius - strip)).sqrt();
    let centre = a + n * across + up * height;
    let end_centre = centre + (z - a);
    // The round runs from the wall to the edge, about its own axis. Its numbers are known here, so
    // it is made from them: sections skinned with a spline need not be exactly a cylinder.
    let to_wall = -n;
    let to_edge = to_wall * across - up * height;
    let turns_with_axis = axis.dot(to_wall.cross(to_edge)) > 0.0;
    let (base, about) = if turns_with_axis {
        (centre, axis)
    } else {
        (end_centre, -axis)
    };
    let mut surface = Surface::from(Cone::create_canonical_bounded_cylinder(
        k,
        &Axis2Placement::from_stored(base, to_wall, about.cross(to_wall)),
        radius,
        0.0,
        det::atan2(height, across).to_degrees(),
        (z - a).length(),
    )?);
    // The move lifts the face's edges off their old parameters and takes this surface as it is.
    // So it must cover the parameters the face did, with the wall's rail and the edge on the same
    // sides as before. The same lay on the same side of the axis also keeps the normal's sense.
    let lay = Lay::of(k, &surface, axis, n)?;
    if lay.along_u != old_lay.along_u {
        surface.swap_uv(k)?;
    }
    let (along, across) = if old_lay.along_u {
        (SurfParamType::U, SurfParamType::V)
    } else {
        (SurfParamType::V, SurfParamType::U)
    };
    if lay.with_axis != old_lay.with_axis {
        surface.reverse(k, along)?;
    }
    if lay.off_wall != old_lay.off_wall {
        surface.reverse(k, across)?;
    }
    surface.reparameterize(k, &old_domain)?;
    Ok((
        surface,
        Contacts {
            centre,
            axis,
            normal: n,
            radius,
            edge: a,
        },
    ))
}
