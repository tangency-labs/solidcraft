//! Where the faces beside a seam run on past its ends: a floor's cut edge going on beyond the
//! foot of a wall that stands inside it. Read from a record, on its own edge and face order.

use std::collections::BTreeSet;

use cad_geom::plane_geom::PlaneGeom;
use cad_geom::vec_geom::Vec3Geom;
use solidcore_record::brep::{Brep, Edge};
use solidcore_record::{Plane, Vec3};

use crate::eval_curve::ExactCurve;

/// How far back past the square plane an edge must leave a seam's end to run on along the seam:
/// the cosine of its angle to the seam, below which the two are square to each other.
const RUNS_BACK: f64 = -1e-6;

/// A face that runs on past an end of a seam.
#[derive(Clone, Debug)]
pub struct RunsOn {
    /// The face's index in the record.
    pub face: usize,
    /// The seam edge that ends there, by its index in the record.
    pub edge: usize,
    /// The plane through the seam's end, square to the seam there.
    pub square: Plane,
}

/// The unit direction of the seam of two surfaces at a point where their normals are `a` and
/// `b`, either way along it; `None` where they touch (or a normal has no length).
pub fn seam_direction(a: Vec3, b: Vec3) -> Option<Vec3> {
    a.cross(b).normalized()
}

/// Whether the seam of a surface with normal `across` runs straight on from a face with normal
/// `from` into one with normal `into`, at a point of the edge between them: its directions in the
/// two ([`seam_direction`]) are within `angle` (radians) of each other. False where it has none.
pub fn seam_runs_straight_on(across: Vec3, from: Vec3, into: Vec3, angle: f64) -> bool {
    match (seam_direction(across, from), seam_direction(across, into)) {
        (Some(a), Some(b)) => {
            cad_geom::vector::angle_between(a.into(), b.into(), 0.0).is_some_and(|x| x <= angle)
        }
        _ => false,
    }
}

/// Whether `point` lies behind the plane through `foot` square to `normal`: on the inner side of
/// a face whose outward normal at `foot` that is. A point of the plane does not.
pub fn lies_behind(point: Vec3, foot: Vec3, normal: Vec3) -> bool {
    (point - foot).dot(normal) < 0.0
}

/// The unit direction in which edge `e` leaves its vertex `v`; `None` where the edge has no
/// curve to read or no length there.
fn leaving(r: &Brep, e: usize, v: u32) -> Option<Vec3> {
    let edge = r.edges.get(e)?;
    let c = ExactCurve::read(edge.parameters()).ok()?;
    let [t0, t1] = edge.interval;
    let (t, sign) = if edge.vertices[0] == v {
        (t0, 1.0)
    } else {
        (t1, -1.0)
    };
    let d = c.derivative(t)?;
    (Vec3::new(d[0], d[1], d[2]) * sign).normalized()
}

/// The unit direction in which `edge` leaves its vertex `v`, from its curve over its interval
/// ([`ExactCurve::at`]); `None` where the curve cannot be read or has no length there.
pub fn direction_from_vertex(edge: &Edge, v: u32) -> Option<Vec3> {
    let curve = ExactCurve::read(edge.parameters()).ok()?;
    let (fraction, sign) = if edge.vertices[0] == v {
        (0.0, 1.0)
    } else {
        (1.0, -1.0)
    };
    let (_, along) = curve.at(edge.interval, fraction)?;
    (along * sign).normalized()
}

/// How far the unit direction `leaves` goes into a face from an end of one of its edges: the
/// cosine of its angle to the direction square to the edge there, on the face's side. That is
/// `across`, turned round where `middle`, the same direction at the edge's middle, points
/// against `inward`, a direction into the face there.
pub fn inward_part(leaves: Vec3, across: Vec3, middle: Vec3, inward: Vec3) -> f64 {
    let sign = if middle.dot(inward) < 0.0 { -1.0 } else { 1.0 };
    leaves.dot(across * sign)
}

/// Every place where a face beside one of the edges `seams` runs on past the seam's end. A
/// seam's end is a vertex only one seam edge has; the face runs on past it where its other edge
/// at that vertex is free (no face across it) and leaves the vertex back past the plane square
/// to the seam. A closed seam edge has no end.
pub fn faces_running_on(r: &Brep, seams: &BTreeSet<usize>) -> Vec<RunsOn> {
    let mut found = Vec::new();
    for &e in seams {
        let Some(edge) = r.edges.get(e) else { continue };
        if edge.vertices[0] == edge.vertices[1] {
            continue;
        }
        for v in edge.vertices {
            let at_v = seams
                .iter()
                .filter(|&&s| r.edges.get(s).is_some_and(|x| x.vertices.contains(&v)))
                .count();
            if at_v != 1 {
                continue;
            }
            let (Some(along), Some(p)) = (leaving(r, e, v), r.vertices.get(v as usize)) else {
                continue;
            };
            let end = Vec3::new(p.point[0], p.point[1], p.point[2]);
            for f in edge.uses.iter().map(|u| u.face) {
                let runs_on = r.edges.iter().enumerate().any(|(g, x)| {
                    g != e
                        && x.vertices.contains(&v)
                        && matches!(x.uses.as_slice(), [u] if u.face == f)
                        && leaving(r, g, v).is_some_and(|d| d.dot(along) < RUNS_BACK)
                });
                if !runs_on {
                    continue;
                }
                if let Some(square) = Plane::from_normal(end, along) {
                    found.push(RunsOn {
                        face: f as usize,
                        edge: e,
                        square,
                    });
                }
            }
        }
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;
    use solidcore_record::brep::{Curve, Edge, EdgeUseRef, Vertex};

    #[test]
    fn a_seam_runs_square_to_both_normals_and_a_point_lies_behind_a_face() {
        let along = seam_direction(Vec3::X * 2.0, Vec3::Y * 3.0).unwrap();
        assert!((along - Vec3::Z).len() < 1e-12, "{along:?}");
        assert!(seam_direction(Vec3::X, Vec3::X).is_none());
        // Straight on over a split line, square at a wall, back on itself over a fold.
        let on = |into: Vec3| seam_runs_straight_on(Vec3::X, Vec3::Y, into, 5e-3);
        assert!(on(Vec3::Y) && on(Vec3::new(0.0, 1.0, 4e-3)));
        assert!(!on(Vec3::new(0.0, 1.0, 6e-3)) && !on(Vec3::Z) && !on(-Vec3::Y) && !on(Vec3::X));
        let foot = Vec3::new(5.0, 1.0, 0.0);
        assert!(lies_behind(Vec3::new(0.0, 0.9, 7.0), foot, Vec3::Y));
        assert!(!lies_behind(Vec3::new(0.0, 1.1, 7.0), foot, Vec3::Y));
        assert!(!lies_behind(Vec3::new(0.0, 1.0, 7.0), foot, Vec3::Y));
    }

    /// An arc from (2, 0) to (0, 2) whose tangents meet in (2, 2): it leaves its start along +y,
    /// and its end, going back, along +x.
    #[test]
    fn an_edge_leaves_each_vertex_along_its_curve_away_from_it() {
        let mut edge = Edge {
            curve: Curve::Spline {
                knots: vec![0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
                points: vec![[2.0, 0.0, 0.0], [2.0, 2.0, 0.0], [0.0, 2.0, 0.0]],
            },
            nurbs: None,
            interval: [0.0, 1.0],
            vertices: [4, 7],
            tolerance: 1e-6,
            uses: Vec::new(),
        };
        let start = direction_from_vertex(&edge, 4).unwrap();
        let end = direction_from_vertex(&edge, 7).unwrap();
        assert!((start - Vec3::Y).len() < 1e-12, "{start:?}");
        assert!((end - Vec3::X).len() < 1e-12, "{end:?}");
        // No length, no direction.
        edge.curve = Curve::Line {
            start: [1.0; 3],
            end: [1.0; 3],
        };
        assert_eq!(direction_from_vertex(&edge, 4), None);
    }

    /// An edge along x with its face on the +y side: a side leaving 4 along it and 3 into
    /// the face, 5 long, goes 3 / 5 = 0.6 into it, whichever way the square direction was taken,
    /// and one leaving to the other side goes out of it.
    #[test]
    fn a_side_goes_into_the_face_by_the_sine_of_its_angle_to_the_edge() {
        let side = Vec3::new(0.8, 0.6, 0.0);
        let inward = Vec3::Y * 3.0;
        for across in [Vec3::Y, -Vec3::Y] {
            let into = inward_part(side, across, across, inward);
            assert!((into - 0.6).abs() < 1e-12, "{into}");
            assert!((inward_part(-side, across, across, inward) + 0.6).abs() < 1e-12);
            assert!(inward_part(Vec3::X, across, across, inward).abs() < 1e-12);
        }
    }

    /// A wall's foot from x = 0 to 20 (the seam, between the wall, face 0, and the floor, face
    /// 1), where the floor's cut edge runs on to x = 30 past one end and its side leaves square
    /// to the seam at the other, and the wall's sides rise from both: only the floor runs on,
    /// past x = 20, cut there by the plane facing +x.
    #[test]
    fn only_the_face_whose_free_edge_goes_on_along_the_seam_runs_on() {
        let points = [
            [0.0, 0.0, 0.0],
            [20.0, 0.0, 0.0],
            [30.0, 0.0, 0.0],
            [0.0, 9.0, 0.0],
            [0.0, 0.0, 5.0],
            [20.0, 0.0, 5.0],
        ];
        let edge = |a: u32, b: u32, faces: &[u32]| Edge {
            curve: Curve::Line {
                start: points[a as usize],
                end: points[b as usize],
            },
            nurbs: None,
            interval: [0.0, 1.0],
            vertices: [a, b],
            tolerance: 1e-6,
            uses: faces
                .iter()
                .map(|&face| EdgeUseRef {
                    face,
                    r#loop: 0,
                    position: 0,
                    upper: false,
                })
                .collect(),
        };
        let r = Brep {
            version: 1,
            tolerance: 1e-6,
            regions: Vec::new(),
            shells: Vec::new(),
            faces: Vec::new(),
            edges: vec![
                edge(0, 1, &[0, 1]),
                // Named towards the seam's end, so read from its far end.
                edge(2, 1, &[1]),
                edge(0, 3, &[1]),
                edge(0, 4, &[0]),
                edge(1, 5, &[0]),
            ],
            vertices: points
                .iter()
                .map(|&point| Vertex {
                    point,
                    tolerance: 1e-6,
                })
                .collect(),
        };
        let found = faces_running_on(&r, &BTreeSet::from([0]));
        assert_eq!(found.len(), 1, "{found:?}");
        assert_eq!((found[0].face, found[0].edge), (1, 0));
        let (o, n) = (found[0].square.origin, found[0].square.normal());
        assert!((o - Vec3::new(20.0, 0.0, 0.0)).len() < 1e-12, "{o:?}");
        assert!(n.cross(Vec3::X).len() < 1e-12, "{n:?}");
        // With the cut edge a seam too, the seam ends at x = 30, where nothing runs on.
        assert!(faces_running_on(&r, &BTreeSet::from([0, 1])).is_empty());
    }
}
