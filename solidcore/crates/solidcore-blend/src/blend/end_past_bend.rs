//! A convex blend whose contact line rolls over a smooth bend of the wall beside its edge just
//! past the edge's end: the end face raised, so that the blend executives can finish the blend
//! on the bend (tangency-labs/solidcraft#41856).
//!
//! Not upstream (solidcore's). Where a blend's edge ends on a slanting face, the contact line on
//! a wall beside the edge runs on past the edge's end before it reaches that face. Where the wall
//! turns smoothly into another face there (a tangent arc of the part's outline), the contact
//! crosses onto that face, and the blend goes on over it: an End past a smooth edge (the blend's
//! design page, `docs/generic-blend.md`). The executives build it where the blend's whole section
//! at the smooth edge lies before the end face, and not where the end face crosses that section.
//!
//! The blend itself does not depend on the end face: the end face only cuts it off. So on the
//! part with the end face raised, clear of that section, the blend is the same blend, carried on
//! further, and the part as it was cuts it off at its own end face. [`plan`] decides where that
//! applies and measures between which heights to raise the face. The application then:
//!
//! 1. raises each end face ([`EndPastBend::end_face`]) by a rise, the faces around it
//!    extended to meet it;
//! 2. blends the edges on that part;
//! 3. cuts away what the raised part holds past the part as it was.
//!
//! The rise is more than what brings the section at the smooth edge before the raised face, and
//! less than what brings the blended edge's own end up to the smooth edge, past which the edge
//! would no longer end on the wall. Both are read in the wall's plane, where the edge, the contact
//! line and the smooth edge are straight lines. Which rises between the two build is the
//! executives' to say: raised further, the blend may run on past the bend's far end, and their
//! recovery of a rail over a smooth edge does not succeed at every place of the crossing, so
//! the application tries more than one ([`EndPastBend::rise`]).
//!
//! Chamfers of straight edges alone are not planned here: each is one flat cut, and
//! [`crate::blend::run_out::plan_chamfer_cut`] carries it over the bend. A chamfer rolled over a
//! bend turns with it as the rounds do, so only one that goes on round a curved edge, and turns
//! with that, is.

use crate::blend::fillet_solver::p1::test_manifold_tangent_rollover;
use crate::blend::fillet_solver::p5::is_concave_edge;
use crate::blend::run_out::{one, RunOutKind};
use crate::blend::straight_wedge::{flat_wedge, straight_along, StraightWedge};
use crate::query::brep::{calculate_bounding_box, BoundingBoxOptions};
use crate::topology::topology_traverser::face_edges;
use crate::topology::{edge, vertex, EdgeId, FaceId, VertexId};
use crate::{Brep, Kernel, Point3, Result, Vec3};

/// The least cosine between the edge's direction out of the part and the end face's outward
/// normal: an edge closer to lying in the end face's plane meets the raised face too far out.
const LEAVES: f64 = 1e-3;

/// The least width of the rise's room, as a part of the rise that brings the edge's end to the
/// smooth edge.
const ROOM: f64 = 1e-3;

/// An end face to raise, and by how much ([`plan`]).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct EndPastBend {
    /// The flat face the blended edge ends on.
    pub end_face: FaceId,
    /// The rises along its outward normal that bring the blend's section at the smooth edge before
    /// it and leave the blended edge ending on the wall: more than the first, less than the second.
    pub between: [f64; 2],
    /// Whether, at the blended edge's other end, the contact line on the bent wall leaves that wall
    /// over a sharp rim beside the end face there, not over the end face's own edge: a deep blend
    /// whose edge starts low over the part's bottom.
    pub leaves_at_the_other_end: bool,
}

impl EndPastBend {
    /// The rise at `part` (0 to 1) of the way through its room.
    #[must_use]
    pub fn rise(&self, part: f64) -> f64 {
        let [least, most] = self.between;
        least + (most - least) * part
    }
}

/// The end faces to raise for the blend `kind` of `edges` of `b` (`each`: every edge's radius or
/// distance), or none where no contact line crosses a smooth bend past its edge's end with the
/// blend's section there across the end face (the module's note).
///
/// An end is read where one picked edge ends at a vertex of three edges, straight and convex
/// between two flat faces, on a third flat face that it leaves the part through. A wall's bend is
/// read where the wall's boundary beside the end face meets a straight smooth edge. Two ends on
/// one face take the rise they both have room for; where there is none, or a picked edge is
/// concave, nothing is planned.
///
/// # Errors
/// The kernel's errors from the topology lookups and the evaluations.
pub fn plan(
    k: &Kernel,
    b: &mut Brep,
    edges: &[EdgeId],
    kind: RunOutKind,
    each: &[f64],
    tangency_tol_rad: f64,
) -> Result<Vec<EndPastBend>> {
    if edges.is_empty() || edges.len() != each.len() {
        return Ok(Vec::new());
    }
    let size = calculate_bounding_box(k, &mut *b, BoundingBoxOptions::default())?
        .size()
        .length();
    if !(size > 0.0 && size.is_finite()) {
        return Ok(Vec::new());
    }
    let tolerance = (size * 1e-9).max(1e-9);
    let mut wedges = Vec::new();
    // the ends of the picked edges that are not straight between flat faces
    let mut turning = Vec::new();
    for (&e, &d) in edges.iter().zip(each) {
        if is_concave_edge(k, b, e)? {
            // its fill would run on past the part's own end face
            return Ok(Vec::new());
        }
        match flat_wedge(k, b, e, tolerance)? {
            Some(w) => wedges.push((w, d)),
            None => turning.extend([edge::start_vertex(b, e)?, edge::end_vertex(b, e)?]),
        }
    }
    let mut rooms: Vec<(FaceId, Room)> = Vec::new();
    for (w, d) in wedges {
        if kind == RunOutKind::Chamfer && !w.vertices.iter().any(|&v| turning.contains(&Some(v))) {
            continue;
        }
        let Some(reach) = one(&w, kind, d, size, tolerance).map(|p| p.reach) else {
            continue;
        };
        for (at, out) in [(0_usize, w.along * -1.0), (1, w.along)] {
            let Some(end) = End::of(k, b, edges, &w, at, out, tolerance)? else {
                continue;
            };
            let [i0, i1] = w.into;
            let other = End::of(k, b, edges, &w, 1 - at, out * -1.0, tolerance)?;
            for (&wall, into) in w.faces.iter().zip([[i0, i1], [i1, i0]]) {
                let Some(room) = end.room(k, b, wall, into, reach, tangency_tol_rad, tolerance)?
                else {
                    continue;
                };
                let room = Room {
                    leaves: match &other {
                        Some(o) => o.leaves_before(
                            k,
                            b,
                            wall,
                            into[0],
                            reach,
                            tangency_tol_rad,
                            tolerance,
                        )?,
                        None => false,
                    },
                    ..room
                };
                match rooms.iter_mut().find(|(f, _)| *f == end.face) {
                    Some((_, held)) => *held = held.shared(room),
                    None => rooms.push((end.face, room)),
                }
            }
        }
    }
    let planned: Option<Vec<EndPastBend>> = rooms
        .iter()
        .map(|&(end_face, room)| {
            room.wide_enough(tolerance).then_some(EndPastBend {
                end_face,
                between: [room.least, room.most],
                leaves_at_the_other_end: room.leaves,
            })
        })
        .collect();
    Ok(planned.unwrap_or_default())
}

/// The rises that build a blend past a bend: more than `least`, less than `most`.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Room {
    least: f64,
    most: f64,
    /// [`EndPastBend::leaves_at_the_other_end`], of any of the contact lines.
    leaves: bool,
}

impl Room {
    fn shared(self, other: Self) -> Self {
        Self {
            least: self.least.max(other.least),
            most: self.most.min(other.most),
            leaves: self.leaves || other.leaves,
        }
    }

    /// Whether it holds rises clear of its ends.
    fn wide_enough(self, tolerance: f64) -> bool {
        self.most - self.least > tolerance.max(self.most * ROOM)
    }
}

/// The end of a blended edge on a flat face it leaves the part through.
struct End {
    face: FaceId,
    vertex: VertexId,
    /// The edge's end.
    at: Point3,
    /// The unit direction of the edge out of the part.
    out: Vec3,
    /// The end face's outward unit normal.
    normal: Vec3,
}

impl End {
    /// The end of `w` at its vertex `index`, `out` the edge's direction there, or `None` where it
    /// is not one [`plan`] reads.
    fn of(
        k: &Kernel,
        b: &mut Brep,
        picked: &[EdgeId],
        w: &StraightWedge,
        index: usize,
        out: Vec3,
        tolerance: f64,
    ) -> Result<Option<Self>> {
        let (Some(&v), Some(&at)) = (w.vertices.get(index), [w.start, w.end].get(index)) else {
            return Ok(None);
        };
        let around = vertex::edges(b, v, None)?;
        if around.len() != 3 || around.iter().filter(|e| picked.contains(e)).count() != 1 {
            return Ok(None);
        }
        let faces = vertex::faces(b, v)?;
        let mut others = faces.iter().filter(|f| !w.faces.contains(f));
        let (3, Some(&face), None) = (faces.len(), others.next(), others.next()) else {
            return Ok(None);
        };
        let Some(normal) = outward_of_plane(k, b, face, tolerance)? else {
            return Ok(None);
        };
        Ok((out.dot(normal) > LEAVES).then_some(Self {
            face,
            vertex: v,
            at,
            out,
            normal,
        }))
    }

    /// The rises that build the blend over the bend of `wall` (`into`: from the edge into it and
    /// into the edge's other face, square to the edge; both contact lines lie `reach` in from the
    /// edge), or `None` where the
    /// contact line does not cross a smooth bend before the end face, or crosses it with the
    /// blend's section there wholly before the end face, which the executives build.
    #[allow(clippy::too_many_arguments)]
    fn room(
        &self,
        k: &Kernel,
        b: &mut Brep,
        wall: FaceId,
        [into, other]: [Vec3; 2],
        reach: f64,
        tangency_tol_rad: f64,
        tolerance: f64,
    ) -> Result<Option<Room>> {
        let Some((from, to)) = self.bend(k, b, wall, tangency_tol_rad, tolerance)? else {
            return Ok(None);
        };
        // in the wall's plane, along the edge out of the part and in from it: how far along the
        // edge's direction the smooth edge's line lies at a depth from the edge
        let flat = |p: Point3| ((p - self.at).dot(self.out), (p - self.at).dot(into));
        let ((s0, t0), (s1, t1)) = (flat(from), flat(to));
        if (t1 - t0).abs() <= tolerance {
            return Ok(None);
        }
        let along_at = |t: f64| s0 + (s1 - s0) * (t - t0) / (t1 - t0);
        let crossed = along_at(reach);
        // the contact line crosses the smooth edge itself, not its line past an end
        if reach <= t0.min(t1) + tolerance || reach >= t0.max(t1) - tolerance {
            return Ok(None);
        }
        // heights over the end face: of the contact line where it crosses the smooth edge (before
        // the end face, or the blend ends first), and of the section there, held in the triangle
        // of the edge's line and the two contact points
        let climb = self.out.dot(self.normal);
        let height = |inward: Vec3| crossed * climb + reach * inward.dot(self.normal);
        let least = (crossed * climb).max(height(other));
        if least <= tolerance || height(into) >= -tolerance {
            return Ok(None);
        }
        Ok(Some(Room {
            least,
            most: along_at(0.0) * climb,
            leaves: false,
        }))
    }

    /// Whether the contact line on `wall`, `reach` in from the edge in the direction `into`, leaves
    /// it at this end over a sharp edge: where the wall's straight boundary along the end face
    /// stops nearer the edge than that, and not at a smooth edge.
    #[allow(clippy::too_many_arguments)]
    fn leaves_before(
        &self,
        k: &Kernel,
        b: &mut Brep,
        wall: FaceId,
        into: Vec3,
        reach: f64,
        tangency_tol_rad: f64,
        tolerance: f64,
    ) -> Result<bool> {
        let Some((rim, far)) = self.beside(b, wall)? else {
            return Ok(false);
        };
        let Some(next) = next_edge(b, wall, rim, far)? else {
            return Ok(false);
        };
        let far = vertex::point(b, far)?;
        let Ok(along) = (far - self.at).unitize() else {
            return Ok(false);
        };
        let straight = match edge::curve(b, rim)? {
            Some(c) => straight_along(c, self.at, along, tolerance)?,
            None => false,
        };
        Ok(straight
            && (far - self.at).dot(into) < reach - tolerance
            && edge::faces(b, next, None)?.len() == 2
            && !test_manifold_tangent_rollover(k, b, next, tangency_tol_rad)?.0)
    }

    /// The edge of `wall` along the end face at the blended edge's end, and its far vertex.
    fn beside(&self, b: &Brep, wall: FaceId) -> Result<Option<(EdgeId, VertexId)>> {
        let mut beside = None;
        for e in face_edges(b, wall)? {
            let ends = [edge::start_vertex(b, e)?, edge::end_vertex(b, e)?];
            if ends.contains(&Some(self.vertex)) && edge::faces(b, e, None)?.contains(&self.face) {
                beside = ends
                    .into_iter()
                    .flatten()
                    .find(|&v| v != self.vertex)
                    .map(|far| (e, far));
            }
        }
        Ok(beside)
    }

    /// The ends of the straight smooth edge at which `wall`'s boundary along the end face stops.
    fn bend(
        &self,
        k: &Kernel,
        b: &mut Brep,
        wall: FaceId,
        tangency_tol_rad: f64,
        tolerance: f64,
    ) -> Result<Option<(Point3, Point3)>> {
        let Some((rim, far)) = self.beside(b, wall)? else {
            return Ok(None);
        };
        let Some(e) = next_edge(b, wall, rim, far)? else {
            return Ok(None);
        };
        let (Some(s), Some(t)) = (edge::start_vertex(b, e)?, edge::end_vertex(b, e)?) else {
            return Ok(None);
        };
        let (from, to) = (vertex::point(b, s)?, vertex::point(b, t)?);
        let Ok(along) = (to - from).unitize() else {
            return Ok(None);
        };
        let straight = match edge::curve(b, e)? {
            Some(c) => straight_along(c, from, along, tolerance)?,
            None => false,
        };
        let two = edge::faces(b, e, None)?.len() == 2;
        Ok(
            (straight && two && test_manifold_tangent_rollover(k, b, e, tangency_tol_rad)?.0)
                .then_some((from, to)),
        )
    }
}

/// The open edge of `wall` that goes on from its edge `rim` at the vertex `far`.
fn next_edge(b: &Brep, wall: FaceId, rim: EdgeId, far: VertexId) -> Result<Option<EdgeId>> {
    for e in face_edges(b, wall)? {
        let (s, t) = (edge::start_vertex(b, e)?, edge::end_vertex(b, e)?);
        if e != rim && s != t && s.is_some() && t.is_some() && [s, t].contains(&Some(far)) {
            return Ok(Some(e));
        }
    }
    Ok(None)
}

/// The outward unit normal of `face` where it is flat.
fn outward_of_plane(k: &Kernel, b: &mut Brep, face: FaceId, tol: f64) -> Result<Option<Vec3>> {
    if crate::blend::carried_face::plane_normal(k, b, face, tol)?.is_none() {
        return Ok(None);
    }
    for e in face_edges(b, face)? {
        let middle = edge::interval(b, e)?.evaluate(0.5);
        for u in edge::edgeuses(b, e, None, None)? {
            let (f, normal) = crate::blend::chamfer_side::outward(k, b, u, middle)?;
            if f == face {
                return Ok(Some(normal));
            }
        }
    }
    Ok(None)
}
