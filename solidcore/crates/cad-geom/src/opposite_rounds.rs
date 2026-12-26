//! Constant-radius rounds of two parallel edges of a convex flat-faced solid with no face in one
//! plane: whether the two remove a common part of it.
//!
//! Each round removes what lies past its cylinder in the corner its edge's two faces make, on
//! those faces carried on where the radius is larger than a face. A blend builds each of the two
//! on its own, with no crease between their cylinders, so where they remove a common point its
//! faces run through each other.

use crate::vector::{cross, dot, length};

/// A flat face of the solid: its outward unit normal and a point of it.
#[derive(Clone, Copy, Debug)]
pub struct Side {
    /// The outward unit normal.
    pub normal: [f64; 3],
    /// A point of the face's plane.
    pub at: [f64; 3],
}

/// A straight convex edge of the solid and the outward unit normals of its two faces.
#[derive(Clone, Copy, Debug)]
pub struct RoundedEdge {
    /// The edge's end points.
    pub ends: [[f64; 3]; 2],
    /// The outward unit normals of the faces the round rolls on.
    pub normals: [[f64; 3]; 2],
}

/// Whether no vertex of a flat-faced solid lies in front of any of its faces by more than `tol`:
/// the solid is then the convex one those faces' planes bound.
#[must_use]
pub fn is_convex(sides: &[Side], vertices: &[[f64; 3]], tol: f64) -> bool {
    sides
        .iter()
        .all(|s| vertices.iter().all(|&v| dot(sub(v, s.at), s.normal) <= tol))
}

/// Whether the rounds of radius `radius` of `first` and `second`, two parallel edges of the
/// convex solid bounded by `sides` with the corners `vertices`, remove a common part of it.
///
/// It is proved by a point of the solid that one round removes and the other removes or
/// touches: a vertex both remove by more than `tol`, or a point of one round's line of contact
/// that the other removes by more than `tol`. So rounds that only just meet are not said to
/// overlap. `false` as well where one round removes the other's edge and keeps its own: the
/// other round is then of an edge that is gone. `false` too where one edge lies in the plane of a
/// face of the other. The solid is convex, so both border one flat face there, whole or split by
/// lines across it. They are pieces of one edge, which have one round, or neighbours whose rounds
/// meet over the face they share, and may use it up.
#[must_use]
pub fn rounds_overlap(
    sides: &[Side],
    vertices: &[[f64; 3]],
    first: &RoundedEdge,
    second: &RoundedEdge,
    radius: f64,
    tol: f64,
) -> bool {
    let (Some(a), Some(b)) = (Round::new(first, radius), Round::new(second, radius)) else {
        return false;
    };
    let apart = sub(b.middle, a.middle);
    if length(cross(a.along, b.along)) > 1e-9
        || a.normals.iter().any(|&n| dot(apart, n).abs() <= tol)
        || a.removes(b.middle, tol) != b.removes(a.middle, tol)
    {
        return false;
    }
    let inside = |q: [f64; 3]| sides.iter().all(|s| dot(sub(q, s.at), s.normal) <= tol);
    let corner = vertices
        .iter()
        .any(|&v| a.removes(v, tol) && b.removes(v, tol));
    let contact = |of: &Round, other: &Round| {
        of.contacts()
            .into_iter()
            .any(|q| inside(q) && other.removes(q, tol))
    };
    corner || contact(&a, &b) || contact(&b, &a)
}

/// The round of one edge, in the plane square to the edge through its middle.
struct Round {
    /// The unit direction of the edge.
    along: [f64; 3],
    middle: [f64; 3],
    /// The point of the cylinder's axis level with `middle`.
    centre: [f64; 3],
    normals: [[f64; 3]; 2],
    /// The cosine of the angle between the two normals.
    cos: f64,
    radius: f64,
}

impl Round {
    fn new(edge: &RoundedEdge, radius: f64) -> Option<Round> {
        let [p, q] = edge.ends;
        let [n, m] = edge.normals;
        let run = sub(q, p);
        let len = length(run);
        let cos = dot(n, m);
        // a zero edge, or two faces in line with each other, has no round
        if len.is_nan() || len <= 0.0 || cos.is_nan() || cos.abs() >= 1.0 - 1e-12 {
            return None;
        }
        let middle = [0, 1, 2].map(|i| f64::midpoint(at(p, i), at(q, i)));
        // `radius` behind both faces: (centre - middle) · normal = -radius for each
        let centre =
            [0, 1, 2].map(|i| at(middle, i) - (at(n, i) + at(m, i)) * radius / (1.0 + cos));
        Some(Round {
            along: run.map(|x| x / len),
            middle,
            centre,
            normals: edge.normals,
            cos,
            radius,
        })
    }

    /// Whether the round removes `q`: `q` lies in the corner from the axis between the two
    /// normals, more than `tol` past the cylinder.
    fn removes(&self, q: [f64; 3], tol: f64) -> bool {
        let w = sub(q, self.centre);
        let slide = dot(w, self.along);
        let w = [0, 1, 2].map(|i| at(w, i) - at(self.along, i) * slide);
        let [n, m] = self.normals;
        let (x, y) = (dot(w, n), dot(w, m));
        // w = α n + β m, with α and β of the signs of these (1 - cos² is positive)
        x - self.cos * y > 0.0 && y - self.cos * x > 0.0 && length(w) > self.radius + tol
    }

    /// The points where the cylinder touches the two faces, level with the edge's middle.
    fn contacts(&self) -> [[f64; 3]; 2] {
        self.normals
            .map(|n| [0, 1, 2].map(|i| at(self.centre, i) + at(n, i) * self.radius))
    }
}

/// Component `i` (0, 1 or 2) of `v`.
fn at(v: [f64; 3], i: usize) -> f64 {
    let [x, y, z] = v;
    match i {
        0 => x,
        1 => y,
        _ => z,
    }
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [0, 1, 2].map(|i| at(a, i) - at(b, i))
}

#[cfg(test)]
mod tests {
    use super::{RoundedEdge, Side, rounds_overlap};

    /// The edge x = 40, z = 20 of a 40 x 30 x 20 block, in two pieces that meet at y = 15, and the
    /// edge x = 0, z = 0 across from it. The pieces share one cylinder, so at no radius do their
    /// rounds run into each other. Each still runs into the round of the edge across from it once
    /// both are large enough.
    #[test]
    fn two_pieces_of_one_edge_have_one_round() {
        let side = |normal, at| Side { normal, at };
        let far = [40.0, 30.0, 20.0];
        let sides = [
            side([-1.0, 0.0, 0.0], [0.0; 3]),
            side([0.0, -1.0, 0.0], [0.0; 3]),
            side([0.0, 0.0, -1.0], [0.0; 3]),
            side([1.0, 0.0, 0.0], far),
            side([0.0, 1.0, 0.0], far),
            side([0.0, 0.0, 1.0], far),
        ];
        let mut vertices = vec![[40.0, 15.0, 20.0]];
        for x in [0.0, 40.0] {
            for y in [0.0, 30.0] {
                vertices.extend([[x, y, 0.0], [x, y, 20.0]]);
            }
        }
        let piece = |from: f64, to: f64| RoundedEdge {
            ends: [[40.0, from, 20.0], [40.0, to, 20.0]],
            normals: [[1.0, 0.0, 0.0], [0.0, 0.0, 1.0]],
        };
        let across = RoundedEdge {
            ends: [[0.0, 0.0, 0.0], [0.0, 30.0, 0.0]],
            normals: [[-1.0, 0.0, 0.0], [0.0, 0.0, -1.0]],
        };
        let overlap = |a: &RoundedEdge, b: &RoundedEdge, r: f64| {
            rounds_overlap(&sides, &vertices, a, b, r, 1e-6)
        };
        let (near, rest) = (piece(0.0, 15.0), piece(15.0, 30.0));
        for r in [0.1, 1.0, 5.0, 19.0, 50.0] {
            assert!(!overlap(&near, &rest, r), "radius {r}");
            assert!(!overlap(&rest, &near, r), "radius {r}");
        }
        assert!(!overlap(&near, &across, 5.0));
        assert!(overlap(&near, &across, 38.0));
        assert!(overlap(&rest, &across, 38.0));
    }

    /// A 40 x 20 block, 30 long, with the edge x = 0, z = 20 bevelled 5 x 5, and a line across the
    /// bevel at y = 15. An edge of the bevel on one side of the line and the other edge on the
    /// other side border one flat face, also where rounds of 14 use it up. The round of the edge
    /// x = 40, z = 0 still runs into both once it is large enough.
    #[test]
    fn edges_of_one_split_face_are_neighbours() {
        let slant = [-f64::sqrt(0.5), 0.0, f64::sqrt(0.5)];
        let (left, top) = ([-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
        let (right, bottom) = ([1.0, 0.0, 0.0], [0.0, 0.0, -1.0]);
        let sides = [
            (left, [0.0; 3]),
            (bottom, [0.0; 3]),
            ([0.0, -1.0, 0.0], [0.0; 3]),
            (right, [40.0, 30.0, 20.0]),
            (top, [40.0, 30.0, 20.0]),
            ([0.0, 1.0, 0.0], [40.0, 30.0, 20.0]),
            (slant, [5.0, 0.0, 20.0]),
        ]
        .map(|(normal, at)| Side { normal, at });
        let corners = [
            [0.0, 0.0],
            [40.0, 0.0],
            [40.0, 20.0],
            [5.0, 20.0],
            [0.0, 15.0],
        ];
        let vertices: Vec<[f64; 3]> = corners
            .iter()
            .flat_map(|&[x, z]| [0.0, 15.0, 30.0].map(|y| [x, y, z]))
            .collect();
        let edge = |[x, z]: [f64; 2], [from, to]: [f64; 2], normals| RoundedEdge {
            ends: [[x, from, z], [x, to, z]],
            normals,
        };
        let overlap = |a: &RoundedEdge, b: &RoundedEdge, r: f64| {
            rounds_overlap(&sides, &vertices, a, b, r, 1e-6)
        };
        let (near, far) = ([0.0, 15.0], [15.0, 30.0]);
        let upper = |part| edge([5.0, 20.0], part, [slant, top]);
        let lower = |part| edge([0.0, 15.0], part, [left, slant]);
        for r in [1.0, 8.0, 14.0, 19.0] {
            for (a, b) in [(upper(near), lower(far)), (upper(far), lower(near))] {
                assert!(!overlap(&a, &b, r), "radius {r}");
                assert!(!overlap(&b, &a, r), "radius {r}");
            }
        }
        let across = edge([40.0, 0.0], [0.0, 30.0], [right, bottom]);
        for a in [upper(near), lower(far)] {
            assert!(!overlap(&a, &across, 30.0));
            assert!(overlap(&a, &across, 60.0));
        }
    }
}
