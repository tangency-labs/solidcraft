//! Where the faces beside a seam run on past its ends: a floor's cut edge going on beyond the
//! foot of a wall that stands inside it. Read from a record, on its own edge and face order.

use std::collections::BTreeSet;

use cad_geom::plane_geom::PlaneGeom;
use cad_geom::vec_geom::Vec3Geom;
use solidcore_record::brep::Brep;
use solidcore_record::{Plane, Vec3};

use crate::eval_curve::ExactCurve;

/// How far back past the square plane an edge must leave a seam's end to run on along the seam:
/// the cosine of its angle to the seam, below which the two are square to each other.
const RUNS_BACK: f64 = -1e-6;

/// The same cosine for an edge that leaves straight back along the seam, within 5e-5 rad.
const STRAIGHT_BACK: f64 = -0.999_999_999;

/// A face that runs on past an end of a seam.
#[derive(Clone, Debug)]
pub struct RunsOn {
    /// The face's index in the record.
    pub face: usize,
    /// The seam edge that ends there, by its index in the record.
    pub edge: usize,
    /// The plane through the seam's end, square to the seam there.
    pub square: Plane,
    /// Whether the face's free edge goes straight on along the seam there, rather than leaning
    /// back from it as an oblique side does.
    pub straight: bool,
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
                let free = r.edges.iter().enumerate().filter(|(g, x)| {
                    *g != e
                        && x.vertices.contains(&v)
                        && matches!(x.uses.as_slice(), [u] if u.face == f)
                });
                let back = free
                    .filter_map(|(g, _)| leaving(r, g, v))
                    .map(|d| d.dot(along))
                    .fold(0.0, f64::min);
                if back >= RUNS_BACK {
                    continue;
                }
                if let Some(square) = Plane::from_normal(end, along) {
                    found.push(RunsOn {
                        face: f as usize,
                        edge: e,
                        square,
                        straight: back <= STRAIGHT_BACK,
                    });
                }
            }
        }
    }
    found
}

/// Whether a face joined to one beside a seam, not beside it itself, runs on past the seam's end:
/// where the edge two faces of one surface share ends exactly at the seam's end, the free edge
/// that goes on along the seam there is the next face's. [`faces_running_on`] names no such face,
/// as it has no part along the seam that a square cut would leave.
pub fn runs_on_across_a_join(r: &Brep, seams: &BTreeSet<usize>) -> bool {
    seams.iter().any(|&e| {
        let Some(edge) = r.edges.get(e).filter(|x| x.vertices[0] != x.vertices[1]) else {
            return false;
        };
        edge.vertices.iter().any(|&v| {
            let at_v = |x: &solidcore_record::brep::Edge| x.vertices.contains(&v);
            let last = !seams
                .iter()
                .any(|&s| s != e && r.edges.get(s).is_some_and(at_v));
            let Some(along) = leaving(r, e, v).filter(|_| last) else {
                return false;
            };
            r.edges.iter().enumerate().any(|(g, x)| {
                at_v(x)
                    && matches!(x.uses.as_slice(), [u] if edge.uses.iter().all(|w| w.face != u.face))
                    && leaving(r, g, v).is_some_and(|d| d.dot(along) < RUNS_BACK)
            })
        })
    })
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
        assert!(found[0].straight);
        // Leaning 45 degrees out from the seam, it runs on, but not straight.
        let mut oblique = r.clone();
        oblique.edges[1].curve = Curve::Line {
            start: [30.0, 10.0, 0.0],
            end: points[1],
        };
        let found_oblique = faces_running_on(&oblique, &BTreeSet::from([0]));
        assert_eq!(found_oblique.len(), 1);
        assert!(!found_oblique[0].straight);
        let (o, n) = (found[0].square.origin, found[0].square.normal());
        assert!((o - Vec3::new(20.0, 0.0, 0.0)).len() < 1e-12, "{o:?}");
        assert!(n.cross(Vec3::X).len() < 1e-12, "{n:?}");
        assert!(!runs_on_across_a_join(&r, &BTreeSet::from([0])));
        // With the cut edge a seam too, the seam ends at x = 30, where nothing runs on.
        assert!(faces_running_on(&r, &BTreeSet::from([0, 1])).is_empty());
        // The floor split at x = 20: the cut edge that runs on is the next face's (2), joined to
        // the floor along the split.
        let mut split = r.clone();
        split.edges[1].uses[0].face = 2;
        split.edges.push(Edge {
            uses: vec![split.edges[0].uses[1], split.edges[1].uses[0]],
            ..edge(1, 3, &[])
        });
        assert!(faces_running_on(&split, &BTreeSet::from([0])).is_empty());
        assert!(runs_on_across_a_join(&split, &BTreeSet::from([0])));
    }
}
