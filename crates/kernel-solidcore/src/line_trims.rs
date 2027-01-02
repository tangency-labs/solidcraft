//! A straight edge's trims on its flat faces, laid again on the edge's line where the kernel left one
//! running past the edge's end (#46356).
//!
//! A cut that ends on an imported edge that lies off its face meets that edge's two trims, which are
//! as far apart as it lies off. The new edge's trims on its two faces are made to end on them, so that
//! each face's loop closes in (u, v). One of the two then runs further along the new edge's own line
//! than the edge does, and a trim is held to its edge at the same parameter: by the gap the trim is off
//! its edge, and the record is refused (Check Body), though the shape is right.
//!
//! Drawn from the edge's line, the trim ends where the edge does. The loop is then open at that corner
//! by the gap, as the kernel itself leaves it where it builds such a trim afresh (a body read in, or
//! cut once more), and the vertex there, which is as wide as the imported edge, covers the gap.

use solidcore_record::Vec3;
use solidcore_record::brep::{Brep, Curve, Curve2, Edge, Face, Loop, Surface, Vertex};
use solidcraft_geom::prelude::*;

/// Lay the trims of `record` that run off their edges (module docs) on them again. A trim is laid only
/// where
/// - its edge is a line and its face flat, and it is straight itself;
/// - an end of it is farther from the edge's than the edge's tolerance, so that the record is refused
///   as it is;
/// - the edge lies on the face, to its tolerance;
/// - at each end the vertex covers both the edge's end and where the trim ended.
///
/// Everything else stays as it is to the bit, every tolerance too.
pub(crate) fn lay(record: &mut Brep) {
    let Brep { faces, edges, vertices, .. } = record;
    for face in faces {
        let Some(plane) = flat(face) else { continue };
        let Face { domain, loops, .. } = face;
        for l in loops {
            let Loop::Edges { edges: uses } = l else { continue };
            for at in uses {
                let Some(edge) = edges.get(at.edge as usize) else { continue };
                let Some(ends) = laid(&plane, edge, &at.pcurve, vertices) else { continue };
                let Curve2::Spline { points, .. } = &mut *at.pcurve else { continue };
                for (point, end) in points.iter_mut().zip(ends) {
                    *point = end;
                    for (side, x) in domain.iter_mut().zip(end) {
                        *side = [side[0].min(x), side[1].max(x)];
                    }
                }
            }
        }
    }
}

/// A flat face's plane: its origin and its two axes, which need be neither of length 1 nor square.
struct Plane([Vec3; 3]);

impl Plane {
    fn at(&self, [x, y]: [f64; 2]) -> Vec3 {
        let Plane([origin, u, v]) = *self;
        origin + u * x + v * y
    }

    /// The (u, v) of the plane's point nearest `p`.
    fn foot(&self, p: Vec3) -> [f64; 2] {
        let Plane([origin, u, v]) = *self;
        let (uu, uv, vv) = (u.dot(u), u.dot(v), v.dot(v));
        let (along_u, along_v) = ((p - origin).dot(u), (p - origin).dot(v));
        let whole = uu * vv - uv * uv;
        [(along_u * vv - along_v * uv) / whole, (along_v * uu - along_u * uv) / whole]
    }
}

fn flat(face: &Face) -> Option<Plane> {
    match face.surface {
        _ if face.nurbs.is_some() => None,
        Surface::Plane { origin, u_axis, v_axis } => Some(Plane([origin.into(), u_axis.into(), v_axis.into()])),
        Surface::PlaneThrough { origin, u_point, v_point } => {
            let origin = Vec3::from(origin);
            Some(Plane([origin, Vec3::from(u_point) - origin, Vec3::from(v_point) - origin]))
        }
        _ => None,
    }
}

/// Where the trim `trim` of `edge` on `plane` starts and ends once it is laid on the edge's line;
/// `None` where it is left as it is ([`lay`]).
fn laid(plane: &Plane, edge: &Edge, trim: &Curve2, vertices: &[Vertex]) -> Option<[[f64; 2]; 2]> {
    let (Curve::Line { start, end }, None, Curve2::Spline { points, .. }) = (&edge.curve, &edge.nurbs, trim) else { return None };
    let &[first, last] = points.as_slice() else { return None };
    let (start, end) = (Vec3::from(*start), Vec3::from(*end));
    let ends = edge.interval.map(|t| start + (end - start) * t);
    // (both are straight, so they are farthest apart at an end)
    let was = [first, last].map(|q| plane.at(q));
    if !was.iter().zip(ends).any(|(p, end)| p.dist(end) > edge.tolerance) {
        return None;
    }
    let feet = ends.map(|p| plane.foot(p));
    let on = feet.iter().zip(ends).all(|(&q, end)| plane.at(q).dist(end) <= edge.tolerance);
    let reaches = |v: u32, p: Vec3| vertices.get(v as usize).is_some_and(|v| p.dist(v.point.into()) <= v.tolerance);
    let covered = edge.vertices.iter().zip(was).zip(ends).all(|((&v, was), end)| reaches(v, was) && reaches(v, end));
    (on && covered).then_some(feet)
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing)]
mod tests {
    use super::*;
    use crate::{box_solid, cylinder};
    use solidcore_ops::record_check::agreement;

    /// How far past its edge's end the long trim runs.
    const GAP: f64 = 0.03;

    /// A 20 x 20 x 10 box, its vertices 0.04 mm wide, and one edge of it on a side along x.
    fn wide_cornered_box() -> (Brep, usize) {
        let mut b = box_solid(Vec3::ZERO, Vec3::new(20.0, 20.0, 10.0)).unwrap().record().clone();
        b.vertices.iter_mut().for_each(|v| v.tolerance = 0.04);
        b.faces.iter_mut().flat_map(|f| &mut f.domain).for_each(|side| *side = [side[0] - 1.0, side[1] + 1.0]);
        let long = b.edges.iter().position(|e| {
            let [p, q] = e.vertices.map(|v| b.vertices[v as usize].point);
            (p[0] - q[0]).abs() == 20.0
        });
        (b, long.unwrap())
    }

    /// The two ends of the first trim of edge `edge`.
    fn trim(b: &mut Brep, edge: usize) -> &mut [[f64; 2]] {
        let at = b.edges[edge].uses[0];
        let Loop::Edges { edges } = &mut b.faces[at.face as usize].loops[at.r#loop as usize] else { panic!("an edge loop") };
        let Curve2::Spline { points, .. } = &mut *edges[at.position as usize].pcurve else { panic!("a straight trim") };
        points
    }

    /// `b` with that trim carried on along its own line, past its end, by `gap`.
    fn carried_on(b: &Brep, edge: usize, gap: f64) -> Brep {
        let mut b = b.clone();
        let points = trim(&mut b, edge);
        let [p, q] = [points[0], points[1]];
        points[1] = std::array::from_fn(|i| q[i] + (q[i] - p[i]) / 20.0 * gap);
        b
    }

    /// A trim that runs 0.03 mm past its edge's end is refused, and passes once it is laid. Every other
    /// trim, every edge, vertex and tolerance is as it was.
    #[test]
    fn a_trim_that_runs_past_its_edge_is_laid_on_it() {
        let (clean, long) = wide_cornered_box();
        agreement(&clean).unwrap();
        let mut b = carried_on(&clean, long, GAP);
        agreement(&b).expect_err("the trim is 0.03 mm off at its end");
        lay(&mut b);
        agreement(&b).unwrap();
        let (laid, was) = (trim(&mut b, long).to_vec(), trim(&mut clean.clone(), long).to_vec());
        for (laid, was) in laid.iter().zip(&was) {
            assert!(laid.iter().zip(was).all(|(x, y)| (x - y).abs() < 1e-12), "{laid:?} against {was:?}");
        }
        trim(&mut b, long).copy_from_slice(&was);
        assert_eq!(b, clean);
    }

    /// Left to the bit: a trim within its edge's tolerance; one whose end, or whose edge's end, the
    /// vertex does not cover; one whose edge is off the face; and a round wall's.
    #[test]
    fn a_trim_that_is_sound_or_that_nothing_covers_is_left() {
        let (clean, long) = wide_cornered_box();
        let near = carried_on(&clean, long, 0.5 * clean.edges[long].tolerance);
        let far = carried_on(&clean, long, 0.05);
        let mut narrow = carried_on(&clean, long, GAP);
        narrow.vertices.iter_mut().for_each(|v| v.tolerance = 0.9 * GAP);
        let mut short = narrow.clone();
        let [near_end, far_end] = short.edges[long].vertices.map(|v| v as usize);
        let [p, q] = [near_end, far_end].map(|v| short.vertices[v].point);
        short.vertices[far_end].point = std::array::from_fn(|i| q[i] + (q[i] - p[i]) / 20.0 * GAP);
        let mut aside = carried_on(&clean, long, GAP);
        let Curve::Line { start, end } = &mut aside.edges[long].curve else { panic!("a straight edge") };
        for p in [start, end] {
            *p = [p[0], p[1] - 0.01, p[2] - 0.01];
        }
        let round = cylinder(Vec3::ZERO, Vec3::Z, 5.0, 10.0).unwrap().record().clone();
        for (what, b) in [
            ("sound", near),
            ("past the vertex", far),
            ("a narrow vertex", narrow),
            ("an edge short of its vertex", short),
            ("off its face", aside),
            ("round", round),
        ] {
            let mut laid = b.clone();
            lay(&mut laid);
            assert_eq!(laid, b, "{what}");
        }
    }
}
