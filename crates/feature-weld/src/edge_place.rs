//! A weld's place on a flat face kept by its distances in from two straight edges of the face
//! (T80, #15130): a spot, stud or seam corner that the part's change slides along with the face
//! keeps where it sits on the face, not only on its plane. Plain numbers here; the edges' lines
//! and inward directions come from the kernel.

/// A straight edge of a flat face: a point on it and the unit direction square to it, in the
/// face's plane, into the face.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FaceEdge {
    pub origin: [f64; 3],
    pub inward: [f64; 3],
}

/// Two edges whose inward directions are closer than this (|cos| above it) are taken as parallel:
/// they say nothing about where along them a place sits.
pub const PARALLEL: f64 = 0.999;

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn sub(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

/// How far `p` lies in from `edge`, square to it.
pub fn distance_in(edge: FaceEdge, p: [f64; 3]) -> f64 {
    dot(sub(p, edge.origin), edge.inward)
}

/// Whether `a` and `b` are one place, but for rounding (1e-9 mm in each coordinate).
pub fn same_place(a: [f64; 3], b: [f64; 3]) -> bool {
    a.iter().zip(b).all(|(x, y)| (x - y).abs() <= 1e-9)
}

/// Whether `a` and `b` can place a point between them: not parallel.
pub fn crossing(a: FaceEdge, b: FaceEdge) -> bool {
    dot(a.inward, b.inward).abs() < PARALLEL
}

/// The point of the face's plane lying `inward[0]` in from `a` and `inward[1]` in from `b`;
/// `None` when the two edges are parallel or a number is not finite.
pub fn place(a: FaceEdge, b: FaceEdge, inward: [f64; 2]) -> Option<[f64; 3]> {
    if !crossing(a, b) {
        return None;
    }
    // p = a.origin + x·a.inward + y·b.inward, both directions in the plane:
    //   x + c·y = inward[0]          (in from a)
    //   c·x + y = inward[1] - (a.origin - b.origin)·b.inward   (in from b)
    let c = dot(a.inward, b.inward);
    let e = inward[1] - dot(sub(a.origin, b.origin), b.inward);
    let det = 1.0 - c * c;
    let x = (inward[0] - c * e) / det;
    let y = (e - c * inward[0]) / det;
    let (o, u, v) = (a.origin, a.inward, b.inward);
    let p = [o[0] + x * u[0] + y * v[0], o[1] + x * u[1] + y * v[1], o[2] + x * u[2] + y * v[2]];
    p.iter().all(|v| v.is_finite()).then_some(p)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(a: [f64; 3], b: [f64; 3]) -> bool {
        a.iter().zip(b).all(|(x, y)| (x - y).abs() < 1e-12)
    }

    #[test]
    fn a_place_comes_back_from_its_distances_in_from_two_edges() {
        // a face in the plane z = 2, its edges along y at x = -20 (in: +x) and along x at y = -20 (in: +y)
        let left = FaceEdge { origin: [-20.0, 7.0, 2.0], inward: [1.0, 0.0, 0.0] };
        let front = FaceEdge { origin: [3.0, -20.0, 2.0], inward: [0.0, 1.0, 0.0] };
        let p = [5.0, -4.0, 2.0];
        let d = [distance_in(left, p), distance_in(front, p)];
        assert_eq!(d, [25.0, 16.0]);
        assert!(place(left, front, d).is_some_and(|q| near(q, p)));
        // the face slid 10 mm along x: the place goes with it
        let slid = FaceEdge { origin: [-10.0, 7.0, 2.0], ..left };
        assert!(place(slid, front, d).is_some_and(|q| near(q, [15.0, -4.0, 2.0])));
    }

    #[test]
    fn edges_at_an_angle_place_it_too() {
        // a tilted plane: the edges' inward directions 60 degrees apart
        let s = 3f64.sqrt() / 2.0;
        let a = FaceEdge { origin: [0.0, 0.0, 0.0], inward: [1.0, 0.0, 0.0] };
        let b = FaceEdge { origin: [0.0, 0.0, 0.0], inward: [0.5, s, 0.0] };
        let p = [4.0, 3.0, 0.0];
        let d = [distance_in(a, p), distance_in(b, p)];
        assert!(place(a, b, d).is_some_and(|q| near(q, p)));
    }

    #[test]
    fn parallel_edges_place_nothing() {
        let a = FaceEdge { origin: [0.0, 0.0, 0.0], inward: [1.0, 0.0, 0.0] };
        let b = FaceEdge { origin: [40.0, 0.0, 0.0], inward: [-1.0, 0.0, 0.0] };
        assert!(!crossing(a, b));
        assert_eq!(place(a, b, [5.0, 35.0]), None);
    }
}
