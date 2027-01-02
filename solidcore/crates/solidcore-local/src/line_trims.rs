//! A straight edge's trim on a flat face, drawn again from the edge's own line where it ends past
//! the edge's end or short of it.
//!
//! Not upstream. A face's loop is made to close in (u, v): each trim ends where the next starts.
//! Where a new straight edge ends on an edge that lies off the face, that edge's trim runs beside
//! its curve. The new edge's trim is then made to end on it, along the new edge's own line but past
//! its end, or short of it where the loose edge bows inwards. A trim is held to its edge at the
//! same parameter, so it is off by the gap there, though every point of it lies on the edge's line.

use crate::eval::vec::VecExt as _;
use crate::math::Vec3;

/// A flat face's plane: (u, v) is the point `origin + u_axis * u + v_axis * v`. The axes need be
/// neither of length 1 nor square to each other.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Plane {
    /// The point at (0, 0).
    pub origin: Vec3,
    /// The step of u.
    pub u_axis: Vec3,
    /// The step of v.
    pub v_axis: Vec3,
}

impl Plane {
    fn at(&self, [u, v]: [f64; 2]) -> Vec3 {
        self.origin + self.u_axis * u + self.v_axis * v
    }

    /// The (u, v) of the plane's point nearest `p` (not finite where the axes span no plane).
    fn foot(&self, p: Vec3) -> [f64; 2] {
        let (u, v, p) = (self.u_axis, self.v_axis, p - self.origin);
        let (uu, uv, vv) = (u.dot(u), u.dot(v), v.dot(v));
        let (pu, pv) = (p.dot(u), p.dot(v));
        let whole = uu * vv - uv * uv;
        [(pu * vv - pv * uv) / whole, (pv * uu - pu * uv) / whole]
    }
}

/// A straight edge and the two vertices it ends at.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Edge {
    /// The points of its line at parameters 0 and 1.
    pub line: [Vec3; 2],
    /// The parameters it starts and ends at.
    pub interval: [f64; 2],
    /// Its tolerance.
    pub tolerance: f64,
    /// The vertex it starts at and the one it ends at: the point and its tolerance.
    pub vertices: [(Vec3, f64); 2],
}

/// Where the straight trim `trim` (where it starts and ends, over the edge's interval) of `edge` on
/// `plane` starts and ends once it is drawn from the edge's line. `None` where the trim is to stay
/// as it is:
/// - it is within the edge's tolerance of the edge at both ends, so all along;
/// - the edge lies off the plane by more than its tolerance;
/// - at an end the vertex does not cover both the edge's end and where the trim ended;
/// - a number is not finite.
#[must_use]
pub fn drawn_from_edge(plane: &Plane, edge: &Edge, trim: [[f64; 2]; 2]) -> Option<[[f64; 2]; 2]> {
    let [from, to] = edge.line;
    let ends = edge.interval.map(|t| from + (to - from) * t);
    let was = trim.map(|uv| plane.at(uv));
    let feet = ends.map(|p| plane.foot(p));
    let within = |a: [Vec3; 2], b: [Vec3; 2], reach: [f64; 2]| {
        let near = a.into_iter().zip(b).map(|(a, b)| a.dist(b));
        near.zip(reach).all(|(gap, reach)| gap <= reach)
    };
    let (corners, reach) = (edge.vertices.map(|v| v.0), edge.vertices.map(|v| v.1));
    let own = [edge.tolerance; 2];
    let laid = !within(was, ends, own)
        && within(feet.map(|uv| plane.at(uv)), ends, own)
        && within(was, corners, reach)
        && within(ends, corners, reach);
    laid.then_some(feet)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The plane z = 5, its axes 2 long and 60 degrees apart as near as the numbers say.
    const SLANTED: Plane = Plane {
        origin: Vec3::new(1.0, 2.0, 5.0),
        u_axis: Vec3::new(2.0, 0.0, 0.0),
        v_axis: Vec3::new(1.0, 1.75, 0.0),
    };

    /// From (1, 2, 5) along x for 10: its trim runs from (0, 0) to (5, 0).
    fn edge() -> Edge {
        let line = [Vec3::new(1.0, 2.0, 5.0), Vec3::new(21.0, 2.0, 5.0)];
        Edge {
            line,
            interval: [0.0, 0.5],
            tolerance: 1e-4,
            vertices: [(line[0], 1e-4), (Vec3::new(11.0, 2.0, 5.0), 0.05)],
        }
    }

    #[test]
    fn a_trim_past_the_end_or_short_of_it_is_drawn_to_the_end() {
        // 0.03 past the edge's end, and 0.03 short of it
        for end in [5.015, 4.985] {
            let laid = drawn_from_edge(&SLANTED, &edge(), [[0.0, 0.0], [end, 0.0]]).unwrap();
            for (found, by_hand) in laid.iter().flatten().zip([0.0, 0.0, 5.0, 0.0]) {
                assert!((found - by_hand).abs() < 1e-12, "{end}: {laid:?}");
            }
        }
    }

    #[test]
    fn a_trim_within_the_tolerance_or_past_what_covers_it_stays() {
        let none = |edge: &Edge, trim: [[f64; 2]; 2]| {
            assert_eq!(
                drawn_from_edge(&SLANTED, edge, trim),
                None,
                "{edge:?}, {trim:?}"
            );
        };
        let past = [[0.0, 0.0], [5.015, 0.0]];
        // 0.00008 past the end; 0.06 past it, where the vertex is 0.05 wide
        none(&edge(), [[0.0, 0.0], [5.00004, 0.0]]);
        none(&edge(), [[0.0, 0.0], [5.03, 0.0]]);
        // the vertex covers the trim's end and not the edge's, 0.06 from it
        let mut short = edge();
        short.vertices[1].0 = Vec3::new(11.06, 2.0, 5.0);
        none(&short, past);
        // the edge 0.01 over the plane
        let mut above = edge();
        above.line = above.line.map(|p| p + Vec3::new(0.0, 0.0, 0.01));
        none(&above, past);
        // axes that span no plane, and a number that is not finite
        let flat = Plane {
            v_axis: SLANTED.u_axis,
            ..SLANTED
        };
        assert_eq!(drawn_from_edge(&flat, &edge(), past), None);
        none(&edge(), [[0.0, 0.0], [f64::NAN, 0.0]]);
    }
}
