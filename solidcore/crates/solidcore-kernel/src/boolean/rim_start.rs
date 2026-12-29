//! A round body's seam turned away from the flat its rim nearly touches, before a boolean
//! (not upstream, tangency-labs/solidcraft#37653).
//!
//! A cone's rim starts and ends at a vertex, where the cone's own seam starts. The vertex and
//! the seam are the surface's parameterisation, not features of the body (#2864). Where the rim
//! passes a flat of the other operand a gap e outside the coincidence reach just there, the
//! seam crosses the flat a hair from the vertex, and three points stand within a few
//! tolerances: the vertex S, its foot on the flat's edge, and the seam's crossing X. With the
//! seam at an angle a to the flat's normal, the foot is e from S, X is e tan(a) from the foot,
//! and S to X is e / cos(a). At e = 1.25e-5 on a cone whose radius grows by tan 60 degrees over
//! the height (a = 30 degrees) the foot and X are one place (7.2e-6) and S is another (1.44e-5
//! from X). The vertex the boolean makes of the foot and X ends the piece of the seam between S
//! and X, which is no longer than the tolerance that vertex needs, so the result cannot be made:
//! two of the three points became one place.
//!
//! Where the foot is farther than two tolerances from S and from X alike, the three are three
//! places, each vertex clear of the next, and the seam stays where it is ([`ONE_PLACE`]): a
//! shell made later can depend on where the seam ends, so it is not moved without need.
//!
//! Nearer than that, no reading of the three distances helps: the pairs do lie on different
//! sides of the coincidence reach. But only the rim, the flat and its edge belong to the bodies.
//! With the seam on another ruling S and X are gone, and the rim passes the flat there as it
//! does anywhere else along it, by the one decision `intersect/curve_class/near_miss.rs` makes.
//!
//! | Rust                          | What                                                     |
//! |-------------------------------|----------------------------------------------------------|
//! | [`turned_operands`]           | copies of the operands with such seams turned, if any   |
//! | `Marker`, `markers`           | the vertices a closed rim and a cone's seam start at     |
//! | `Walls`                       | the other operand's faces on analytic surfaces          |
//! | `Walls::nearly_touched_at`    | whether the seam crosses one of them a hair from its end |
//! | `SeamChain`, `seam_chain`     | the cones whose seams run on from the vertex, as one     |
//! | `clear_turn`                  | the angle that takes the seams farthest from the walls   |
//!
//! No tolerance is widened: the reach here only says which seams to turn. The turned body is
//! the same point set. Deviations: none (no upstream counterpart). No recursion.

use crate::error::Result;
use crate::geom::axis2_placement::Axis2Placement;
use crate::geom::tol::{coincidence_reach_3d, contact_tol_3d};
use crate::kernel::Kernel;
use crate::math::{det, Point3};
use crate::query::face::p1::calculate_bounding_box;
use crate::surface::implicit::{AnalyticSupport, Implicit};
use crate::surface::surface::{Surface, SurfaceKind};
use crate::topology::brep::seam_turn::{turn_seam, turned_by};
use crate::topology::{edge, face, vertex, Brep, EdgeId, FaceId, VertexId};

const OP: &str = "boolean::rim_start::turned_operands";

/// How long, in contact tolerances, the piece of a seam between its end and the wall it
/// crosses may be for the seam to be turned. The vertices the boolean makes of points two
/// tolerances apart need a few tolerances themselves; a piece ten long is clear of them, and
/// is left as it is.
const SHORT_PIECE: f64 = 10.0;

/// How far apart, in contact tolerances, two points may be for the vertices made of them to be
/// one: each vertex reaches one tolerance.
const ONE_PLACE: f64 = 2.0;

/// How far along the rim, as a share of it, the rim must have left the wall again either side
/// of its start: a rim that runs along a wall is no near miss at one place.
const RIM_STEP: f64 = 1.0 / 64.0;

/// The angles tried, multiples of the golden angle: any few of them are spread round the turn,
/// and none lies on a regular prism's symmetry with the seam, where the next flat stands.
const TURNS: [f64; 8] = [1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0];

/// The golden angle, in radians: the turn times one less the golden ratio's inverse.
const GOLDEN_ANGLE: f64 = 2.399_963_229_728_653;

/// The bisections that find a seam's crossing: an interval of doubles is down to its rounding.
const CROSSING_STEPS: usize = 60;

/// Copies of the operands `a` and `b` in which every cone's seam that ends a hair outside a wall
/// of the other operand is turned away from that operand's walls ([`turn_seam`]); `None` where
/// neither has one, which is nearly every boolean and costs a look at the vertices seams end at.
///
/// The face ids are the operands' own; a turned face's seam edge, and its rims' edges and start
/// vertices, are made again, the body's attributes following them.
///
/// # Errors
///
/// Those of the topology walks, the evaluations, the copies and [`turn_seam`]. The operands are
/// not changed: the caller goes on with them as they are.
pub(crate) fn turned_operands(k: &mut Kernel, a: &Brep, b: &Brep) -> Result<Option<(Brep, Brep)>> {
    let in_a = turns(k, a, b)?;
    let in_b = turns(k, b, a)?;
    if in_a.is_empty() && in_b.is_empty() {
        return Ok(None);
    }
    // (trial copies: the operands are used again where the boolean of the copies fails, so no
    // cache built on a turned copy may reach the operands' faces)
    let mut first = a.clone_for_trial_keeping_definitions()?;
    let mut second = b.clone_for_trial_keeping_definitions()?;
    for (body, turned) in [(&mut first, in_a), (&mut second, in_b)] {
        for (f, surface) in turned {
            k.check_cancelled(OP)?;
            turn_seam(k, body, f, surface)?;
        }
    }
    Ok(Some((first, second)))
}

/// Records a seam beside another operand's wall without turning it or making trial bodies.
/// The first boolean keeps the operands as they came; only a refusal can use the turn.
///
/// # Errors
///
/// Those of the topology and surface queries and evaluations, including cancellation.
pub(crate) fn note_near_touches(k: &Kernel, a: &Brep, b: &Brep) -> Result<()> {
    for (body, other) in [(a, b), (b, a)] {
        let markers = markers(k, body)?;
        if markers.is_empty() {
            continue;
        }
        let walls = Walls::of(other)?;
        for marker in markers {
            k.check_cancelled(OP)?;
            if walls.nearly_touched_at(k, body, &marker)? {
                let _ = k.near_touches.resolve();
                return Ok(());
            }
        }
    }
    Ok(())
}

/// The faces of `body` whose seams are turned away from the walls of `other`, each with its
/// surface turned.
fn turns(k: &Kernel, body: &Brep, other: &Brep) -> Result<Vec<(FaceId, Surface)>> {
    let markers = markers(k, body)?;
    let mut turned: Vec<(FaceId, Surface)> = Vec::new();
    if markers.is_empty() {
        return Ok(turned);
    }
    let walls = Walls::of(other)?;
    for marker in markers {
        k.check_cancelled(OP)?;
        if turned.iter().any(|(f, _)| *f == marker.face)
            || !walls.nearly_touched_at(k, body, &marker)?
        {
            continue;
        }
        let Some(chain) = seam_chain(k, body, &marker)? else {
            continue;
        };
        let Some(by) = clear_turn(k, &chain, &walls) else {
            continue;
        };
        for (f, position, sense) in &chain.faces {
            if turned.iter().any(|(g, _)| g == f) {
                continue;
            }
            if let Some(surface) = body.face(*f)?.surface.as_ref() {
                turned.push((*f, turned_by(k, surface, position, by * sense)?));
            }
        }
    }
    Ok(turned)
}

/// A vertex that is only where a closed rim and a cone's seam start.
struct Marker {
    vertex: VertexId,
    /// The closed rim.
    rim: EdgeId,
    /// The seam edge that ends at the vertex.
    seam: EdgeId,
    /// The cone's or cylinder's face the seam closes.
    face: FaceId,
}

/// The markers of `body`: one for each cone's or cylinder's seam at each such vertex.
fn markers(k: &Kernel, body: &Brep) -> Result<Vec<Marker>> {
    let mut found = Vec::new();
    for &f in body.face_list() {
        if cone_position(body, f)?.is_none() {
            continue;
        }
        for seam in seams_of(body, f)? {
            let (start, end) = edge::start_end_vertices(body, seam)?;
            if start == end {
                continue;
            }
            for v in [start, end].into_iter().flatten() {
                if let Some(rim) = vertex::regular_periodic_trim_edge(k, body, v)? {
                    found.push(Marker {
                        vertex: v,
                        rim,
                        seam,
                        face: f,
                    });
                }
            }
        }
    }
    Ok(found)
}

/// The seam edges of face `f`: both their sides on it.
fn seams_of(body: &Brep, f: FaceId) -> Result<Vec<EdgeId>> {
    let mut seams = Vec::new();
    for e in face::p4::edges(body, f, None, false, None)? {
        if !seams.contains(&e)
            && edge::faces(body, e, None)?.as_slice() == [f]
            && vertex::is_seam_edge(body, e)?
        {
            seams.push(e);
        }
    }
    Ok(seams)
}

/// The placement of face `f`'s surface, a cone or a cylinder; `None` for any other.
fn cone_position(body: &Brep, f: FaceId) -> Result<Option<Axis2Placement>> {
    Ok(match body.face(f)?.surface.as_ref().map(Surface::kind) {
        Some(SurfaceKind::Cone(cone)) => Some(*cone.rev().position()),
        _ => None,
    })
}

/// The faces of an operand on analytic surfaces, each with its surface's equation.
struct Walls<'a> {
    body: &'a Brep,
    faces: Vec<(FaceId, Implicit)>,
}

impl<'a> Walls<'a> {
    fn of(body: &'a Brep) -> Result<Self> {
        let mut faces = Vec::new();
        for &f in body.face_list() {
            if let Some(support) = body.face(f)?.surface.as_ref().and_then(AnalyticSupport::of) {
                faces.push((f, support.implicit()));
            }
        }
        Ok(Self { body, faces })
    }

    /// Whether `marker`'s seam crosses one of these walls a hair from the marker's vertex, the
    /// two not one place: the crossing is at the wall's face and closer to the vertex than
    /// [`SHORT_PIECE`] contact tolerances, the vertex or the crossing is past the coincidence
    /// reach of the vertex's foot on the wall (within it, all three are one place, as
    /// `near_miss` groups them), one of them is within [`ONE_PLACE`] contact tolerances of the
    /// foot (past it, all three are places of their own), and the rim either side of the vertex
    /// is on the vertex's side of the wall and farther off.
    fn nearly_touched_at(&self, k: &Kernel, body: &Brep, marker: &Marker) -> Result<bool> {
        let short = SHORT_PIECE * contact_tol_3d(k);
        let at = vertex::point(body, marker.vertex)?;
        let zone = vertex::tolerance(body, marker.vertex)?;
        let (Some(rim), Some(seam)) = (
            edge::curve(body, marker.rim)?,
            edge::curve(body, marker.seam)?,
        ) else {
            return Ok(false);
        };
        let rim_at = |share: f64| -> Result<Point3> {
            rim.evaluate_point(k, edge::interval(body, marker.rim)?.evaluate(share))
        };
        let on_seam = edge::interval(body, marker.seam)?;
        let starts = edge::start_end_vertices(body, marker.seam)?.0 == Some(marker.vertex);
        let (near, far) = if starts {
            (on_seam.min(), on_seam.max())
        } else {
            (on_seam.max(), on_seam.min())
        };
        for (f, wall) in &self.faces {
            let gap = wall.signed_distance(at);
            let reach =
                coincidence_reach_3d(k, zone, self.body.face(*f)?.tolerance, at.max_dimension());
            // (a gap that is not a number is no near miss)
            let near_miss = gap.abs() <= short;
            if !near_miss {
                continue;
            }
            let side = gap.signum();
            let leaves = |p: Point3| wall.signed_distance(p) * side > 2.0 * gap.abs().max(reach);
            if !leaves(rim_at(RIM_STEP)?) || !leaves(rim_at(1.0 - RIM_STEP)?) {
                continue;
            }
            if wall.signed_distance(seam.evaluate_point(k, far)?) * side >= 0.0 {
                continue;
            }
            let (mut before, mut after) = (near, far);
            for _ in 0..CROSSING_STEPS {
                let middle = before + (after - before) * 0.5;
                if wall.signed_distance(seam.evaluate_point(k, middle)?) * side > 0.0 {
                    before = middle;
                } else {
                    after = middle;
                }
            }
            let crossing = seam.evaluate_point(k, after)?;
            let Some(normal) = wall.unit_normal(at) else {
                continue;
            };
            let foot = at - normal * gap;
            let across = crossing.distance(foot);
            let one_place = gap.abs() <= reach && across <= reach;
            let three_places = gap.abs().min(across) > ONE_PLACE * contact_tol_3d(k);
            if one_place || three_places || crossing.distance(at) > short {
                continue;
            }
            if calculate_bounding_box(k, self.body, *f, false)?.contains_point(crossing, short) {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

/// The cones and cylinders whose seams run on from one another, turned together so that no rim
/// between two of them is left with two vertices.
struct SeamChain {
    /// Each face with its surface's placement and which way it turns: 1 with the first face's
    /// axis, -1 where its own axis points the other way.
    faces: Vec<(FaceId, Axis2Placement, f64)>,
    /// The vertices the seams end at.
    ends: Vec<Point3>,
}

/// The chain of `marker`'s face: a neighbour joins where its seam ends at a vertex one of the
/// chain's seams ends at, and the turn takes that vertex to the same place about both axes.
/// `None` where a seam of a face that cannot join ends at the marker's own vertex, which would
/// then stay where it is.
fn seam_chain(k: &Kernel, body: &Brep, marker: &Marker) -> Result<Option<SeamChain>> {
    let Some(first) = cone_position(body, marker.face)? else {
        return Ok(None);
    };
    let mut faces = vec![(marker.face, first, 1.0)];
    let mut vertices: Vec<VertexId> = Vec::new();
    let mut ends = Vec::new();
    let mut next = 0;
    while let Some(&(f, ..)) = faces.get(next) {
        next += 1;
        for seam in seams_of(body, f)? {
            let (start, end) = edge::start_end_vertices(body, seam)?;
            for v in [start, end].into_iter().flatten() {
                if vertices.contains(&v) {
                    continue;
                }
                vertices.push(v);
                let at = vertex::point(body, v)?;
                ends.push(at);
                for e in vertex::edges(body, v, None)? {
                    if !vertex::is_seam_edge(body, e)? {
                        continue;
                    }
                    for g in edge::faces(body, e, None)? {
                        if faces.iter().any(|(h, ..)| *h == g) {
                            continue;
                        }
                        let joins = cone_position(body, g)?.and_then(|position| {
                            let sense = position.z_axis().dot(first.z_axis()).signum();
                            let apart = turned_point(&position, at, GOLDEN_ANGLE * sense)
                                .distance(turned_point(&first, at, GOLDEN_ANGLE));
                            (apart <= contact_tol_3d(k)).then_some((g, position, sense))
                        });
                        match joins {
                            Some(joined) => faces.push(joined),
                            None if v == marker.vertex => return Ok(None),
                            None => {}
                        }
                    }
                }
            }
        }
    }
    Ok(Some(SeamChain { faces, ends }))
}

/// The angle, of [`TURNS`] golden angles, that takes the vertices `chain`'s seams end at
/// farthest from `walls`: the least distance of any to any wall is greatest. A wall a vertex
/// lies on at every angle (the plane of its rim) is not counted for it. `None` where even that
/// angle leaves one within a near miss of a wall.
fn clear_turn(k: &Kernel, chain: &SeamChain, walls: &Walls<'_>) -> Option<f64> {
    let (_, position, _) = chain.faces.first()?;
    let short = SHORT_PIECE * contact_tol_3d(k);
    let mut clear = TURNS.map(|n| (n * GOLDEN_ANGLE, f64::INFINITY));
    for &end in &chain.ends {
        let turned = clear.map(|(by, _)| turned_point(position, end, by));
        // (a cone's tip, on the axis, stays where it is at every angle)
        if turned.iter().all(|p| p.distance(end) <= short) {
            continue;
        }
        for (_, wall) in &walls.faces {
            let off = turned.map(|p| wall.distance(p));
            if off.iter().all(|d| *d <= short) {
                continue;
            }
            for ((_, least), d) in clear.iter_mut().zip(off) {
                *least = least.min(d);
            }
        }
    }
    clear
        .into_iter()
        .max_by(|a, z| a.1.total_cmp(&z.1))
        .filter(|(_, least)| *least > short)
        .map(|(by, _)| by)
}

/// `p` turned by `by` radians about `position`'s Z axis, as [`turned_by`] turns a surface.
fn turned_point(position: &Axis2Placement, p: Point3, by: f64) -> Point3 {
    let (sin, cos) = det::sin_cos(by);
    let axis = position.z_axis();
    let from = p - position.origin();
    let along = axis * from.dot(axis);
    let across = from - along;
    position.origin() + along + across * cos + axis.cross(across) * sin
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    use super::*;
    use crate::primitive::api_primitives::{create_box, create_cone, create_cylinder};

    /// A cone of 60 degrees standing on z = 0, its rim of radius 3.25 starting on the X axis,
    /// and a block whose side stands `gap` outside the rim there.
    fn cone_beside_a_flat(k: &mut Kernel, gap: f64) -> (Brep, Brep) {
        let flare = det::tan(crate::math::PI / 3.0);
        let cone = create_cone(k, Point3::ZERO, 3.25, 3.25 + 2.0 * flare, 2.0).unwrap();
        let corner = Point3::new(-10.0, -10.0, 0.0);
        let block = create_box(k, corner, 13.25 + gap, 20.0, 3.0).unwrap();
        (cone, block)
    }

    /// The least distance of a vertex of `body` on z = 0 from the flat at x = `flat`.
    fn nearest_vertex(body: &Brep, flat: f64) -> f64 {
        let mut nearest = f64::INFINITY;
        for &v in body.vertex_list() {
            let p = vertex::point(body, v).unwrap();
            if p.z.abs() < 1e-9 {
                nearest = nearest.min((flat - p.x).abs());
            }
        }
        nearest
    }

    /// The seam is turned where the rim's start is a near miss of the flat: at 1.25e-5 and
    /// 2.5e-5 its foot on the flat is past 1e-5 of it. At 0.5e-5 the foot is within that of the
    /// start and of the seam's crossing (0.5e-5 / tan 60 degrees = 2.9e-6), one place. The
    /// crossing is within 2e-5 of the foot at 3.4e-5 (1.96e-5) and past it at 3.6e-5 (2.08e-5),
    /// three places, and at 1e-3 the piece of the seam is 1.15e-3 long. The turned cone keeps its
    /// faces and has one start vertex to each rim.
    #[test]
    fn a_seam_is_turned_only_from_a_near_miss_at_its_end() {
        let mut k = Kernel::default();
        for (gap, turns) in [
            (0.5e-5, false),
            (1.25e-5, true),
            (2.5e-5, true),
            (3.4e-5, true),
            (3.6e-5, false),
            (1e-3, false),
        ] {
            let (cone, block) = cone_beside_a_flat(&mut k, gap);
            for cone_first in [true, false] {
                let (a, b) = if cone_first {
                    (&cone, &block)
                } else {
                    (&block, &cone)
                };
                let turned = turned_operands(&mut k, a, b).unwrap();
                assert_eq!(turned.is_some(), turns, "gap {gap:e}");
                let Some((a, b)) = turned else {
                    continue;
                };
                let now = if cone_first { a } else { b };
                assert_eq!(now.face_list(), cone.face_list());
                assert_eq!(now.vertex_list().len(), cone.vertex_list().len());
                assert_eq!(now.edge_list().len(), cone.edge_list().len());
                let flat = 3.25 + gap;
                assert!(nearest_vertex(&cone, flat) < 1e-4);
                assert!(nearest_vertex(&now, flat) > 0.1, "gap {gap:e}");
                // turned about the cone's axis: its rims' starts are still on the rims
                for v in now.vertex_list() {
                    let p = vertex::point(&now, *v).unwrap();
                    let radius = 3.25 + p.z * det::tan(crate::math::PI / 3.0);
                    assert!((det::hypot(p.x, p.y) - radius).abs() < 1e-7, "{p:?}");
                }
            }
        }
    }

    /// A cylinder's seam runs beside a flat its rim nearly touches and never crosses it: it
    /// stays where it is.
    #[test]
    fn a_cylinder_beside_a_flat_keeps_its_seam() {
        let mut k = Kernel::default();
        let pin = create_cylinder(&mut k, Point3::ZERO, 3.25, 2.0).unwrap();
        let corner = Point3::new(-10.0, -10.0, 0.0);
        let block = create_box(&mut k, corner, 13.25 + 1.25e-5, 20.0, 3.0).unwrap();
        assert!(turned_operands(&mut k, &pin, &block).unwrap().is_none());
    }
}
