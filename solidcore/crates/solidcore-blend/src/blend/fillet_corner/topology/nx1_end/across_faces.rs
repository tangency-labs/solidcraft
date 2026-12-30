//! The End of a convex round or chamfer across its end face G and the face H that G runs on
//! into smoothly.
//!
//! A block stands on a floor whose far part curves up into a wall. Its upright edge is rounded,
//! and the round is wide enough that one of its contact lines meets the block's foot past the
//! flat floor, on the curved part. G is then the floor, H the curve at the wall's foot, T the
//! smooth edge between them and F the block's side the contact line runs down. The round ends on
//! G as far as T's line, then on H.
//!
//! | Point | Meaning |
//! |---|---|
//! | V | the filleted edge's end, the corner's vertex |
//! | P | the far end of F's edge E on G, where E, T and N (F's edge on H) meet |
//! | S | where the round crosses T's line continued past P into the block |
//! | R | where the contact line on F ends, on N |
//!
//! The End's rib is S∩G from the other contact line's end to S and S∩H from S to R. The cap is
//! two faces split along T's line from S to P ([`SeamCap`]), which lies on both surfaces.
//!
//! Which faces the end crosses is decided before anything is built, in closed form: the filleted
//! edge is straight between two planes, so the round is a circular cylinder and its contact
//! lines are straight ([`planar_section`]); T is a straight edge; G is a plane; H is a circular
//! cylinder with its axis along T. S is a root of a quadratic, and so is R. Nothing is sampled,
//! and nothing is tried after another construction failed.
//!
//! A chamfer of one size there is the plane through the same two contact lines, so all of this
//! holds for it too, with S where T's line crosses that plane.
//!
//! At a round boss's foot T is an arc and H a torus about T's axis ([`Ring`]). There the filleted
//! edge has to stand square on G, so the blend is upright on T's plane: S is where two circles
//! cross (a circle and a line for a chamfer), R where a line along the torus's axis meets it, and
//! the cap is split along T's circle.
//!
//! [`SeamCap`]: crate::blend::fillet_corner::p3::SeamCap

use super::{invalid, tangent_leaving, CURVE_TOL, DIR_TOL};
use crate::blend::blend_corner::end::side_edgeuse_across_end_face_run_on;
use crate::blend::blend_corner::rollover::SeamEnd;
use crate::blend::fill_past_rim::exact_implicit_of;
use crate::blend::fillet_corner::p3::FilletCorner;
use crate::blend::fillet_executive::session::SolverObject;
use crate::blend::fillet_geom::p1::{FilStatus, FilletBrep, FilletGeomId};
use crate::blend::fillet_solver::p1::{
    FilletSolver, FilletSurfaceGenerator, FilletSurfaceGeneratorType,
};
use crate::blend::fillet_tangent_rollover::{
    planar_section, prismatic_profile, PlanarSection, Profile,
};
use crate::error::{EntityRef, Result};
use crate::geom::global_solver::SolverOperation;
use crate::intersect::point_class::PointClassType;
use crate::intersect::surface_intersector::p1::{IntersectionPointType, SrfIndex};
use crate::kernel::Kernel;
use crate::math::{Point3, Vec3};
use crate::surface::implicit::Implicit;
use crate::surface::surface::p4::NoObject;
use crate::surface::surface::p5::DropPointOptions;
use crate::topology::edgeuse::p1 as eu1;
use crate::topology::{edge, Brep, EdgeId, EdgeuseId, FaceId, VertexId};

/// An End across G and H (module docs).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct AcrossFaces {
    /// The corner's side (0 or 1) whose contact line ends on H.
    pub side: usize,
    /// P, H and S: the cap's split runs from S to P, H is the wall.
    pub seam: SeamEnd,
    /// G.
    pub end_face: FaceId,
    /// E, F's edge on G from V to P.
    pub side_edge: EdgeId,
    /// N, F's edge on H from P.
    pub next_edge: EdgeId,
    /// N's edge use on F.
    pub next_use: EdgeuseId,
    /// R, on N.
    pub rail_end: Point3,
    /// R's parameter on N.
    pub rail_end_param: f64,
    /// The solver's rail that ends at R.
    pub rail: usize,
    /// The other contact of the ball whose contact on F is R.
    pub other_contact: Point3,
    /// The centre of T's circle, where T is an arc; `None` where it is straight.
    pub arc_centre: Option<Point3>,
}

/// H where T is an arc: the torus about T's axis whose tube touches G along T.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Ring {
    /// T's centre, on G.
    centre: Point3,
    /// The unit axis, square to G.
    axis: Vec3,
    /// T's radius, the torus's major radius.
    radius: f64,
    /// The tube's radius.
    tube: f64,
    /// The height of the tube's centres over G, along the axis: the tube's radius either way.
    rise: f64,
}

impl Ring {
    /// `at` from the axis, square to it.
    fn flat(&self, at: Point3) -> Vec3 {
        let v = at - self.centre;
        v - self.axis * v.dot(self.axis)
    }
}

/// A contact line of the round and where it crosses its side edge's line.
struct Side {
    /// The face it runs along.
    face: FaceId,
    /// The side edge, a line, and its far end.
    edge: EdgeId,
    far: VertexId,
    /// The solver's rail.
    rail: usize,
    /// Whether the crossing lies past the side edge's far end by more than the tolerance.
    past: bool,
}

/// The section of a blend between its contacts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Section {
    /// A round's: the shorter arc of the ball's circle.
    Arc,
    /// A chamfer's: the chord.
    Chord,
}

/// A blend's two faces, its signed offsets on them, and its section.
type BlendFaces = ([FaceId; 2], [f64; 2], Section);

/// The solver's faces, signed offsets and section, where it is a constant round of one radius or
/// a constant chamfer of one size that rolled nowhere; `None` for any other blend.
fn blend_faces(target: &Brep, solver: &SolverObject) -> Result<Option<BlendFaces>> {
    let SolverObject::ConstantRadius(cr) = solver else {
        return Ok(None);
    };
    let fs = &cr.solver;
    let shape = match fs
        .fillet_surface_generator()
        .map(FilletSurfaceGenerator::fillet_surface_generator_type)
    {
        Some(FilletSurfaceGeneratorType::Circular) if fs.chamfer.is_none() => Section::Arc,
        Some(FilletSurfaceGeneratorType::Linear) if fs.chamfer_section_feet.is_none() => {
            Section::Chord
        }
        _ => return Ok(None),
    };
    let one_radius = cr.fillet_radius(0)?.to_bits() == cr.fillet_radius(1)?.to_bits();
    let rolled =
        fs.rolled_faces.iter().any(Option::is_some) || fs.rolled_edges.iter().any(Option::is_some);
    if !one_radius || rolled {
        return Ok(None);
    }
    let [Some(u0), Some(u1)] = fs.edgeuses else {
        return Ok(None);
    };
    let (Some(f0), Some(f1)) = (eu1::face(target, u0)?, eu1::face(target, u1)?) else {
        return Ok(None);
    };
    let mut offsets = [0.0; 2];
    for (i, offset) in offsets.iter_mut().enumerate() {
        let Some(slot) = fs.surface(i)? else {
            return Ok(None);
        };
        *offset = slot.surface.offset_distance();
    }
    Ok((f0 != f1).then_some(([f0, f1], offsets, shape)))
}

/// The contact line on `side`'s face against its side edge; `None` where the side edge is no
/// straight edge from `vertex` between one of `faces` and another face, or the two lines do not
/// cross within the tolerance.
fn contact_line_at_side(
    k: &Kernel,
    target: &Brep,
    section: &PlanarSection,
    faces: [FaceId; 2],
    offsets: [f64; 2],
    side: EdgeuseId,
    vertex: VertexId,
) -> Result<Option<Side>> {
    let tol = target.tolerance();
    let Some(e) = eu1::edge(target, side)? else {
        return Ok(None);
    };
    if edge::is_closed(target, e)? {
        return Ok(None);
    }
    let (start, end) = (edge::start_vertex(target, e)?, edge::end_vertex(target, e)?);
    let far = if start == Some(vertex) {
        end
    } else if end == Some(vertex) {
        start
    } else {
        None
    };
    let Some(far) = far else {
        return Ok(None);
    };
    let bounded = edge::faces(target, e, None)?;
    let Some(rail) = faces.iter().position(|f| bounded.contains(f)) else {
        return Ok(None);
    };
    let (Some(&face), Some(&offset)) = (faces.get(rail), offsets.get(rail)) else {
        return Ok(None);
    };
    let Some(contact) = section.contact(rail, offset) else {
        return Ok(None);
    };
    match edge::curve(target, e)? {
        Some(curve) if curve.is_line(k, 3, CURVE_TOL)?.is_some() => {}
        _ => return Ok(None),
    }
    let v = target.vertex(vertex)?.point;
    let to_far = target.vertex(far)?.point - v;
    let Ok(u) = to_far.unitize() else {
        return Ok(None);
    };
    // both lines lie on the face's plane: contact + s d and v + l u
    let d = section.d;
    let (a, b) = (d.dot(u), contact - v);
    let det = 1.0 - a * a;
    if det.is_nan() || det <= DIR_TOL {
        return Ok(None);
    }
    let l = (b.dot(u) - a * b.dot(d)) / det;
    let s = (a * b.dot(u) - b.dot(d)) / det;
    let miss = (contact + d * s).distance(v + u * l);
    if !(miss <= tol && l.is_finite()) {
        return Ok(None);
    }
    Ok(Some(Side {
        face,
        edge: e,
        far,
        rail,
        past: l - to_far.dot(u) > tol,
    }))
}

/// The real roots of `a t^2 + 2 b t + c`, the smaller first; `None` without two apart.
fn roots(a: f64, b: f64, c: f64) -> Option<[f64; 2]> {
    let disc = b * b - a * c;
    if !(a > 0.0 && disc > 0.0) {
        return None;
    }
    // the root of the larger size first, the other from their product: no cancellation
    let q = -(b + disc.sqrt().copysign(b));
    let (t0, t1) = (q / a, c / q);
    (t0.is_finite() && t1.is_finite()).then_some(if t0 <= t1 { [t0, t1] } else { [t1, t0] })
}

/// Whether `q`, on the circle about the origin through the contacts `a0` and `a1`, lies strictly
/// between them on the round's arc (the shorter one), farther than `tol` from both.
fn between_contacts(a0: Vec3, a1: Vec3, q: Vec3, tol: f64) -> bool {
    let n = a0.cross(a1);
    a0.cross(q).dot(n) > 0.0
        && q.cross(a1).dot(n) > 0.0
        && (q - a0).length() > tol
        && (q - a1).length() > tol
}

/// Where the line `w0 + t w1` crosses the chord from `a0` to `a1`, all square to the unit `d`: its
/// parameter, if that is inside the chord by more than `tol` at both ends.
fn chord_crossing([a0, a1]: [Vec3; 2], [w0, w1]: [Vec3; 2], d: Vec3, tol: f64) -> Option<f64> {
    let along = (a1 - a0).unitize().ok()?;
    let across = d.cross(along);
    let slope = w1.dot(across);
    if slope.is_nan() || slope.abs() <= DIR_TOL {
        return None;
    }
    let t = (a0 - w0).dot(across) / slope;
    let q = w0 + w1 * t;
    ((q - a0).dot(along) > tol && (a1 - q).dot(along) > tol).then_some(t)
}

/// S: where the blend first crosses T's line continued from `p` along the unit `out`, if it
/// crosses that line exactly once between its contacts, past `p` by more than `tol`. The end
/// curve then passes from G to H once: T's line and the blend's section cross once, so
/// the two contact lines stand on the two sides of T's line.
fn crossing_of_t(
    section: &PlanarSection,
    shape: Section,
    contacts: [Point3; 2],
    p: Point3,
    out: Vec3,
    tol: f64,
) -> Option<Point3> {
    let centre = section.m + section.x * section.centre.0 + section.y * section.centre.1;
    let square = |v: Vec3| v - section.d * v.dot(section.d);
    let [a0, a1] = contacts.map(|c| square(c - centre));
    let (w0, w1) = (square(p - centre), square(out));
    let a = w1.dot(w1);
    if a.is_nan() || a <= DIR_TOL {
        return None;
    }
    if shape == Section::Chord {
        let t = chord_crossing([a0, a1], [w0, w1], section.d, tol)?;
        return (t > tol).then(|| p + out * t);
    }
    let found = roots(a, w0.dot(w1), w0.dot(w0) - a0.dot(a0))?;
    let on_arc = |t: f64| between_contacts(a0, a1, w0 + w1 * t, tol);
    match found {
        [first, second] if first > tol && on_arc(first) && !on_arc(second) => Some(p + out * first),
        _ => None,
    }
}

/// R: the one point where the contact line `contact + s d` crosses H (`circle`, about its axis
/// in the frame `x`, `y` at `p`) on N, strictly inside it; with its parameter on N.
#[allow(clippy::too_many_arguments)] // the contact line, H's circle and its frame, and N
fn rail_end_on(
    k: &Kernel,
    target: &Brep,
    contact: Point3,
    d: Vec3,
    circle: ((f64, f64), f64),
    p: Point3,
    [x, y]: [Vec3; 2],
    n: EdgeId,
) -> Result<Option<(Point3, f64)>> {
    let (c, radius) = circle;
    let from = contact - p;
    let q = (from.dot(x) - c.0, from.dot(y) - c.1);
    let v = (d.dot(x), d.dot(y));
    let a = v.0 * v.0 + v.1 * v.1;
    if a.is_nan() || a <= DIR_TOL {
        return Ok(None);
    }
    let Some(found) = roots(
        a,
        q.0 * v.0 + q.1 * v.1,
        q.0 * q.0 + q.1 * q.1 - radius * radius,
    ) else {
        return Ok(None);
    };
    one_on_edge(k, target, found.map(|s| contact + d * s), n)
}

/// R at a ring: the one point where the contact line `contact + s d`, along the ring's axis,
/// crosses the torus on N, strictly inside it; with its parameter on N.
fn rail_end_on_ring(
    k: &Kernel,
    target: &Brep,
    contact: Point3,
    d: Vec3,
    ring: &Ring,
    n: EdgeId,
) -> Result<Option<(Point3, f64)>> {
    let gap = ring.flat(contact).length() - ring.radius;
    let square = ring.tube * ring.tube - gap * gap;
    let climb = d.dot(ring.axis);
    if square.is_nan() || square <= 0.0 || climb.is_nan() || climb.abs() <= DIR_TOL {
        return Ok(None);
    }
    let from = (contact - ring.centre).dot(ring.axis);
    let half = square.sqrt();
    let ends =
        [ring.rise - half, ring.rise + half].map(|height| contact + d * ((height - from) / climb));
    one_on_edge(k, target, ends, n)
}

/// The one of the points `found` that lies on N, strictly inside it, with its parameter there;
/// `None` where neither or both do, or one is at an end of N.
fn one_on_edge(
    k: &Kernel,
    target: &Brep,
    found: [Point3; 2],
    n: EdgeId,
) -> Result<Option<(Point3, f64)>> {
    let tol = target.tolerance().max(edge::tolerance(target, n)?);
    let (Some(start), Some(end), Some(curve)) = (
        edge::start_vertex(target, n)?,
        edge::end_vertex(target, n)?,
        edge::curve(target, n)?,
    ) else {
        return Ok(None);
    };
    let ends = [target.vertex(start)?.point, target.vertex(end)?.point];
    let interval = edge::interval(target, n)?;
    let mut on_n = None;
    for at in found {
        if ends.iter().any(|e| e.distance(at) <= tol) {
            return Ok(None);
        }
        let dropped =
            curve.drop_point(k, &interval, at, None, tol, None, SolverOperation::Minimize)?;
        if dropped.success && dropped.distance <= tol {
            if on_n.is_some() {
                return Ok(None);
            }
            on_n = Some((at, dropped.parameter));
        }
    }
    Ok(on_n)
}

/// The ring past T, the arc `circle` (its centre, axis and radius) through `p`: G is the plane of
/// T's circle, and H a torus about its axis whose tube touches that plane along T. `None` for any
/// other pair of faces.
fn ring_past(
    k: &Kernel,
    target: &Brep,
    [end_face, wall]: [FaceId; 2],
    p: Point3,
    circle: (Point3, Vec3, f64),
) -> Result<Option<Ring>> {
    let tol = target.tolerance();
    let (centre, axis, radius) = circle;
    let (Ok(axis), Some(floor)) = (
        axis.unitize(),
        crate::topology::face::p2::surface(target, end_face)?,
    ) else {
        return Ok(None);
    };
    let plane = floor.clone_for_evaluation()?.is_planar(k, tol)?;
    let Some(Implicit::Torus {
        centre: middle,
        axis: about,
        major,
        minor,
    }) = exact_implicit_of(k, target, wall)?
    else {
        return Ok(None);
    };
    let Ok(normal) = plane.normal.unitize() else {
        return Ok(None);
    };
    let along = |v: Vec3| v.cross(axis).length() <= DIR_TOL;
    let rise = (middle - centre).dot(axis);
    let aside = (middle - centre - axis * rise).length();
    let touches = plane.is_planar
        && along(normal)
        && (centre - plane.point).dot(normal).abs() <= tol
        && (p - centre).dot(axis).abs() <= tol
        && ((p - centre).length() - radius).abs() <= tol
        && along(about)
        && aside <= tol
        && (major - radius).abs() <= tol
        && (rise.abs() - minor).abs() <= tol
        && minor > tol
        && major > minor;
    Ok(touches.then_some(Ring {
        centre,
        axis,
        radius,
        tube: minor,
        rise,
    }))
}

/// S at a ring: where the blend, upright on G, crosses T's circle continued from `p` along the
/// unit `out`, if it crosses it exactly once between its contacts, less than a quarter turn on
/// from `p` and past it by more than `tol`; the two contact lines stand on the two sides of T's
/// circle then. The arc from `p` to S has to stay on the block's side of the other side edge,
/// through `corner` along `other_way`: it lies in the triangle of its ends and the point where its
/// end tangents meet, so that point's side is asked for. (On F's side it leaves F's edge into the
/// block, and the triangle with it.)
#[allow(clippy::too_many_arguments)] // the blend's section, T's circle and the cap's other side
fn crossing_of_ring(
    section: &PlanarSection,
    shape: Section,
    contacts: [Point3; 2],
    p: Point3,
    out: Vec3,
    ring: &Ring,
    (corner, other_way): (Point3, Vec3),
    tol: f64,
) -> Option<Point3> {
    if section.d.cross(ring.axis).length() > DIR_TOL {
        return None;
    }
    let [a0, a1] = contacts.map(|c| ring.flat(c));
    let square = ring.radius * ring.radius;
    let (found, inside) = match shape {
        Section::Arc => {
            let ball = section.m + section.x * section.centre.0 + section.y * section.centre.1;
            let q = ring.flat(ball);
            let (apart, r) = (q.dot(q), a0 - q);
            if apart.is_nan() || apart.sqrt() <= tol {
                return None;
            }
            // v on both circles: v . v = R^2 and |v - q| = r
            let foot = 0.5 * (square + apart - r.dot(r)) / apart;
            let half = square / apart - foot * foot;
            if half.is_nan() || half <= 0.0 {
                return None;
            }
            let across = ring.axis.cross(q) * half.sqrt();
            let found = [q * foot - across, q * foot + across];
            (
                found,
                found.map(|v| between_contacts(a0 - q, a1 - q, v - q, tol)),
            )
        }
        Section::Chord => {
            let chord = a1 - a0;
            let ts = roots(chord.dot(chord), a0.dot(chord), a0.dot(a0) - square)?;
            let found = ts.map(|t| a0 + chord * t);
            let within = |t: f64, v: Vec3| {
                t > 0.0 && t < 1.0 && (v - a0).length() > tol && (v - a1).length() > tol
            };
            let ([t0, t1], [v0, v1]) = (ts, found);
            (found, [within(t0, v0), within(t1, v1)])
        }
    };
    let (([v, _], [true, false]) | ([_, v], [false, true])) = (found, inside) else {
        return None;
    };
    let e = ring.flat(p);
    if !(v.dot(e) > 0.0 && (v - e).dot(out) > tol) {
        return None;
    }
    let tangents_meet = (e + v) * (square / (square + e.dot(v)));
    let from = ring.flat(corner);
    let w = other_way.unitize().ok()?;
    let inward = (e - from) - w * (e - from).dot(w);
    ((tangents_meet - from).dot(inward) > 0.0).then(|| ring.centre + v)
}

/// The End of the blend of `solver` at `vertex` across its end face and the next one (module
/// docs), where all of it is proved: the blend is a constant round of one radius, or a constant
/// chamfer of one size, between two planes along a straight edge; both side edges are straight
/// and lie on one planar face G; exactly one contact line runs past its side edge, where G runs
/// on smoothly into H across an edge T; T is straight and H a circular cylinder along it, or T is
/// an arc, H a torus about its axis and the filleted edge square to G ([`Ring`]); the blend
/// crosses T's line once, at S; and that contact line ends inside F's edge on H. `None` for
/// every other corner: a plane H is G itself, so an End there needs no second face, and an end
/// that runs on over more than one smooth edge is not built.
///
/// # Errors
/// Those of the topology walks, the closed form's evaluations and drops, and the tangency test.
pub(super) fn end_across_faces(
    k: &Kernel,
    target: &mut Brep,
    solver: &SolverObject,
    vertex: VertexId,
    sides: [EdgeuseId; 2],
    tangency_tol_radians: f64,
) -> Result<Option<AcrossFaces>> {
    let Some((faces, offsets, shape)) = blend_faces(target, solver)? else {
        return Ok(None);
    };
    let Some(filleted) = solver.base().edgeuse(0)?.map(|eu| eu1::edge(target, eu)) else {
        return Ok(None);
    };
    let Some(filleted) = filleted? else {
        return Ok(None);
    };
    if !edge::is_manifold(target, filleted)?
        || crate::blend::fillet_solver::p5::is_concave_edge(k, target, filleted)?
    {
        return Ok(None);
    }
    let Some(section) = planar_section(k, target, filleted, faces, offsets)? else {
        return Ok(None);
    };
    let (Some(contact0), Some(contact1)) = (
        section.contact(0, offsets[0]),
        section.contact(1, offsets[1]),
    ) else {
        return Ok(None);
    };
    let contacts = [contact0, contact1];
    let mut lines = [None, None];
    for (line, side) in lines.iter_mut().zip(sides) {
        *line = contact_line_at_side(k, target, &section, faces, offsets, side, vertex)?;
    }
    let [Some(line0), Some(line1)] = lines else {
        return Ok(None);
    };
    if line0.rail == line1.rail || line0.past == line1.past {
        return Ok(None);
    }
    let (side, missed, other) = if line0.past {
        (0, line0, line1)
    } else {
        (1, line1, line0)
    };
    // G: the one face across both side edges
    let across = |line: &Side| -> Result<Option<FaceId>> {
        let bounded = edge::faces(target, line.edge, None)?;
        Ok(match bounded.as_slice() {
            [a, b] if *a == line.face => Some(*b),
            [a, b] if *b == line.face => Some(*a),
            _ => None,
        })
    };
    let Some(end_face) = across(&missed)?.filter(|g| !faces.contains(g)) else {
        return Ok(None);
    };
    if across(&other)? != Some(end_face) {
        return Ok(None);
    }
    // N and H past P, T between G and H
    let far = missed.far;
    let Some(on_e) = edge::edgeuse_of_face(target, missed.edge, Some(missed.face))? else {
        return Ok(None);
    };
    let Some(next_use) = side_edgeuse_across_end_face_run_on(
        k,
        target,
        on_e,
        far,
        missed.face,
        crate::math::rad_to_deg(tangency_tol_radians),
    )?
    else {
        return Ok(None);
    };
    let (Some(next_edge), Some(on_wall)) =
        (eu1::edge(target, next_use)?, eu1::radial(target, next_use)?)
    else {
        return Ok(None);
    };
    let Some(wall) = eu1::face(target, on_wall)? else {
        return Ok(None);
    };
    let Some(t) = crate::topology::vertex::edges(target, far, None)?
        .into_iter()
        .find(|&x| x != missed.edge && x != next_edge)
    else {
        return Ok(None);
    };
    let tol = target.tolerance();
    // T's circle, where it is an arc
    let circle = match edge::curve(target, t)? {
        Some(curve) if curve.is_line(k, 3, CURVE_TOL)?.is_some() => None,
        Some(curve) => match crate::blend::blend_corner::end::circle_of(k, curve, tol)? {
            Some(circle) => Some(circle),
            None => return Ok(None),
        },
        None => return Ok(None),
    };
    let Some(Ok(out)) = tangent_leaving(k, target, t, far)?.map(|away| (-away).unitize()) else {
        return Ok(None);
    };
    let (Some(&contact), Some(&opposite)) = (contacts.get(missed.rail), contacts.get(other.rail))
    else {
        return Ok(None);
    };
    let p = target.vertex(far)?.point;
    let (split, end_on_n) = if let Some(circle) = circle {
        let Some(ring) = ring_past(k, target, [end_face, wall], p, circle)? else {
            return Ok(None);
        };
        let corner = target.vertex(vertex)?.point;
        let other_way = target.vertex(other.far)?.point - corner;
        let Some(split) = crossing_of_ring(
            &section,
            shape,
            contacts,
            p,
            out,
            &ring,
            (corner, other_way),
            tol,
        ) else {
            return Ok(None);
        };
        (
            split,
            rail_end_on_ring(k, target, contact, section.d, &ring, next_edge)?,
        )
    } else {
        // G a plane and H a cylinder, both holding T's line
        let axis = if out.x.abs() < 0.5 { Vec3::X } else { Vec3::Y };
        let Ok(x) = (axis - out * axis.dot(out)).unitize() else {
            return Ok(None);
        };
        let y = out.cross(x);
        let frame = [out, x, y];
        let flat = matches!(
            prismatic_profile(k, target, end_face, p, p, frame, tol)?,
            Some(Profile::Line { h, .. }) if h.abs() <= tol
        );
        // by its shape, not its kind: a wall another step went over is held as a B-spline
        let Some(Implicit::Cone {
            origin,
            axis,
            radius,
            tan_angle,
        }) = exact_implicit_of(k, target, wall)?
        else {
            return Ok(None);
        };
        let along = axis.cross(out).length();
        if tan_angle != 0.0 || radius <= tol || along.is_nan() || along > DIR_TOL {
            return Ok(None);
        }
        let c = ((origin - p).dot(x), (origin - p).dot(y));
        let off = (c.0 * c.0 + c.1 * c.1).sqrt() - radius;
        if !flat || off.is_nan() || off.abs() > tol {
            return Ok(None);
        }
        let Some(split) = crossing_of_t(&section, shape, contacts, p, out, tol) else {
            return Ok(None);
        };
        (
            split,
            rail_end_on(
                k,
                target,
                contact,
                section.d,
                (c, radius),
                p,
                [x, y],
                next_edge,
            )?,
        )
    };
    let Some((rail_end, rail_end_param)) = end_on_n else {
        return Ok(None);
    };
    Ok(Some(AcrossFaces {
        side,
        seam: SeamEnd {
            vertex: far,
            at: p,
            wall,
            split,
        },
        end_face,
        side_edge: missed.edge,
        next_edge,
        next_use,
        rail_end,
        rail_end_param,
        rail: missed.rail,
        other_contact: opposite + (rail_end - contact),
        arc_centre: circle.map(|(centre, _, _)| centre),
    }))
}

/// Places the contact line's end of an End across two faces ([`AcrossFaces`]) at R, where the
/// closed form has it, if the rail's search did not end it there: its point, its place on N and
/// the ball's two contacts, from which the round is traced. Nothing for any other corner.
///
/// # Errors
/// Those of the lookups and the drops onto the round's two faces.
pub(crate) fn place_rail_end(
    k: &Kernel,
    pseudo: &mut FilletBrep,
    corner: &FilletCorner,
    solver: &FilletSolver,
    geometry: FilletGeomId,
) -> Result<()> {
    use crate::blend::fillet_geom::p4::set_vertex_point;
    let Some(across) = corner.across_faces else {
        return Ok(());
    };
    let Some(&fv) = corner.vertices.get(across.side) else {
        return Err(invalid("an End across two faces without its rail's end"));
    };
    let on_n = Some(EntityRef::Edgeuse(across.next_use));
    let record = pseudo.fillet_vertex(fv)?;
    let found = record.is_processed()
        && record.point_class() == PointClassType::Edgeuse
        && record.point_class_object() == on_n
        && record.end_face_run_on() == Some(across.next_use)
        && pseudo.vertex_point(fv)?.distance(across.rail_end) <= corner.approx_tol_3d;
    if found {
        return Ok(());
    }
    let Some(vu) = pseudo.vu_at_rail_end(fv, Some(geometry), None, None)? else {
        return Err(invalid("an End across two faces whose rail has no end"));
    };
    let mut contacts = [across.other_contact; 2];
    if let Some(own) = contacts.get_mut(across.rail) {
        *own = across.rail_end;
    }
    let mut section = pseudo.fillet_vertexuse(vu)?.tsect_pnt().clone();
    for (i, index) in [SrfIndex::First, SrfIndex::Second].into_iter().enumerate() {
        let (Some(slot), Some(&at)) = (solver.surface(i)?, contacts.get(i)) else {
            return Err(invalid("a round without its two faces' surfaces"));
        };
        let base = slot.surface.base_surface();
        let domain = base.natural_uv_domain_with_nurb(k)?;
        let dropped = base.drop_point::<NoObject>(k, at, &domain, &DropPointOptions::default())?;
        if !dropped.success {
            return Err(invalid("a round's contact off its face's surface"));
        }
        *section.uv_pos_mut(index) = dropped.result_uv;
    }
    section.curve_parameter = across.rail_end_param;
    section.point_type = IntersectionPointType::Crossing;
    let end = pseudo.fillet_vertexuse_mut(vu)?;
    end.set_tsect_pnt(&section);
    end.set_side_edgeuse(Some((across.next_use, 1)));
    set_vertex_point(pseudo.brep_mut(), fv, across.rail_end)?;
    let record = pseudo.fillet_vertex_mut(fv)?;
    record.set_point_class(PointClassType::Edgeuse, on_n);
    record.set_end_face_run_on(Some(across.next_use));
    record.set_original_t_param(across.rail_end_param);
    record.set_status(FilStatus::Processed);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{between_contacts, chord_crossing, crossing_of_ring, roots, Ring, Section};
    use crate::blend::fillet_tangent_rollover::PlanarSection;
    use crate::math::Vec3;

    /// The two roots come in order whichever sign the middle term has, and a double root or none
    /// is no crossing.
    #[test]
    fn a_quadratics_roots_come_in_order() {
        assert_eq!(roots(1.0, -3.0, 5.0), Some([1.0, 5.0]));
        assert_eq!(roots(1.0, 3.0, 5.0), Some([-5.0, -1.0]));
        assert_eq!(roots(1.0, 1.0, 1.0), None);
        assert_eq!(roots(1.0, 0.0, 1.0), None);
        assert_eq!(roots(0.0, 1.0, 1.0), None);
    }

    /// A line that crosses a chamfer's chord is told from one that passes its end or runs along it.
    #[test]
    fn a_line_across_a_chamfers_chord_is_told() {
        let chord = [Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0)];
        let up = Vec3::new(0.0, 1.0, 0.0);
        let at = |x: f64, way: Vec3| {
            chord_crossing(chord, [Vec3::new(x, -1.0, 0.0), way], Vec3::Z, 1e-6)
        };
        assert!(at(0.25, up).is_some_and(|t| (t - 1.75).abs() < 1e-12));
        assert_eq!(at(1.5, up), None);
        assert_eq!(at(0.0, up), None);
        assert_eq!(at(0.25, Vec3::new(-1.0, 1.0, 0.0)), None);
    }

    /// A point of the round's arc is told from the rest of its circle and from the contacts.
    #[test]
    fn a_point_between_the_contacts_is_told() {
        let (a0, a1) = (Vec3::new(1.0, 0.0, 0.0), Vec3::new(0.0, 1.0, 0.0));
        assert!(between_contacts(a0, a1, Vec3::new(0.6, 0.8, 0.0), 1e-6));
        assert!(!between_contacts(a0, a1, Vec3::new(-0.6, 0.8, 0.0), 1e-6));
        assert!(!between_contacts(a0, a1, Vec3::new(-0.6, -0.8, 0.0), 1e-6));
        assert!(!between_contacts(a0, a1, a0, 1e-6));
    }

    /// A block's upright edge at the origin, its sides along +x and +y, blended 5 (contacts
    /// (5, 0) and (0, 5), the ball's centre (5, 5)), on a floor that runs on into a ring about
    /// (10, 4) of radius 7: T's circle leaves the side y = 0 at x = 10 - sqrt(33), and crosses
    /// each blend once between its contacts. With the ring about (30, 4) no blend reaches it.
    #[test]
    fn a_ring_s_circle_is_crossed_once_between_the_contacts() {
        let at = |x: f64, y: f64| Vec3::new(x, y, 0.0);
        let section = PlanarSection {
            d: Vec3::Z,
            ends: [at(0.0, 0.0), Vec3::new(0.0, 0.0, 9.0)],
            m: at(0.0, 0.0),
            x: Vec3::X,
            y: Vec3::Y,
            n2: [(0.0, 1.0), (1.0, 0.0)],
            centre: (5.0, 5.0),
        };
        let crossing = |shape: Section, centre: Vec3| {
            let ring = Ring {
                centre,
                axis: Vec3::Z,
                radius: 7.0,
                tube: 2.0,
                rise: 2.0,
            };
            let p = at(centre.x - 33.0_f64.sqrt(), 0.0);
            let out = Vec3::Z.cross(p - centre).unitize().unwrap() * -1.0;
            crossing_of_ring(
                &section,
                shape,
                [at(5.0, 0.0), at(0.0, 5.0)],
                p,
                out,
                &ring,
                (at(0.0, 0.0), Vec3::Y),
                1e-6,
            )
        };
        let near = at(10.0, 4.0);
        let s = crossing(Section::Arc, near).unwrap();
        assert!(((s - near).length() - 7.0).abs() < 1e-12);
        assert!(((s - at(5.0, 5.0)).length() - 5.0).abs() < 1e-12);
        assert!(s.x > 0.0 && s.x < 5.0 && s.y > 0.0 && s.y < 5.0);
        let s = crossing(Section::Chord, near).unwrap();
        assert!(((s - near).length() - 7.0).abs() < 1e-12);
        assert!((s.x + s.y - 5.0).abs() < 1e-12 && s.x > 0.0 && s.y > 0.0);
        assert_eq!(crossing(Section::Arc, at(30.0, 4.0)), None);
        assert_eq!(crossing(Section::Chord, at(30.0, 4.0)), None);
    }
}
