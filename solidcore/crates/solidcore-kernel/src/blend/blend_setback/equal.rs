//! Not upstream: corners that are one corner moved.
//!
//! The G1 fill between planes and its certificate are a function of the corner's faces, edges,
//! radii, setbacks and tolerance ([`super::graph::graph_g1`]). A rigid motion that takes one
//! corner's to another's, face for face and edge for edge, takes the one's fill to the other's:
//! convexity, tangency and the energy it is chosen by are the same before and after it. So a corner
//! certified convex certifies every corner equal to it, and at the same degree. (One that is not
//! says nothing here: each such corner is searched itself.)
//!
//! The fill itself is made at each corner ([`super::Probe::degree`]), never moved there: moved
//! points differ in their last bits, and which of two copies of an edge the blend's stitch keeps,
//! and with it the order of the body's faces, can turn on those.

use super::{Edge, Face};
use crate::math::{Point3, Vec3};

/// How far two products of unit vectors may differ and be one: their own rounding.
const ROUNDING: f64 = 4.0 * f64::EPSILON;

/// A corner between planes as its G1 fill takes it: edge i between faces i and `i + 1`.
#[derive(Debug, Clone, PartialEq)]
pub struct CornerShape {
    /// Each edge's unit direction away from the vertex.
    away: Vec<Vec3>,
    /// Each face's unit normal out of the material.
    normals: Vec<Vec3>,
    radii: Vec<f64>,
    setbacks: Vec<f64>,
    tol: f64,
}

impl CornerShape {
    /// The corner of `faces`, all planes through its vertex, and `edges` set back by `setbacks`,
    /// filled to `tol`. `None` where a face is no plane or the edges do not run round the vertex in
    /// the faces' order.
    #[must_use]
    pub fn of(faces: &[Face], edges: &[Edge], setbacks: &[f64], tol: f64) -> Option<Self> {
        let n = faces.len();
        let point: Point3 = faces.first()?.point;
        let round = edges
            .iter()
            .enumerate()
            .all(|(i, e)| e.faces == [i, (i + 1) % n]);
        let planes = faces.iter().all(|f| !f.is_curved() && f.point == point);
        (n >= 3 && edges.len() == n && setbacks.len() == n && round && planes).then(|| Self {
            away: edges.iter().map(|e| e.away).collect(),
            normals: faces.iter().map(|f| f.normal).collect(),
            radii: edges.iter().map(|e| e.radius).collect(),
            setbacks: setbacks.to_vec(),
            tol,
        })
    }

    /// The setbacks it was made with.
    #[must_use]
    pub fn setbacks(&self) -> &[f64] {
        &self.setbacks
    }

    /// Whether `other` is this corner moved: the same radii, setbacks and tolerance to the bit, and
    /// between any two of its directions and normals the same angle to their rounding. All those
    /// angles fix the vectors up to a rotation and a mirroring; the side the first two edges turn
    /// to rules the mirroring out.
    #[must_use]
    pub fn same_as(&self, other: &Self) -> bool {
        let bits = |a: &[f64], b: &[f64]| {
            a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.to_bits() == y.to_bits())
        };
        if self.tol.to_bits() != other.tol.to_bits()
            || !bits(&self.radii, &other.radii)
            || !bits(&self.setbacks, &other.setbacks)
        {
            return false;
        }
        let vectors =
            |c: &Self| -> Vec<Vec3> { c.away.iter().chain(&c.normals).copied().collect() };
        let (a, b) = (vectors(self), vectors(other));
        let angles = a.iter().zip(&b).enumerate().all(|(i, (ai, bi))| {
            a.iter()
                .zip(&b)
                .skip(i)
                .all(|(aj, bj)| (ai.dot(*aj) - bi.dot(*bj)).abs() <= ROUNDING)
        });
        angles
            && match (self.turn(), other.turn()) {
                (Some(x), Some(y)) => x * y > 0.0,
                _ => false,
            }
    }

    /// The volume of the first two edges' directions and the normal of the face they share.
    fn turn(&self) -> Option<f64> {
        let (a, b) = (self.away.first()?, self.away.get(1)?);
        Some(a.cross(*b).dot(*self.normals.get(1)?))
    }
}

#[cfg(test)]
#[allow(clippy::unwrap_used)] // test helpers
mod tests {
    use super::super::scale::ModelRound;
    use super::super::{fill_hole, fill_hole_probe, model_rounds, FillStats, Probe, Round};
    use super::*;
    use crate::kernel::Kernel;

    /// A box's corner at `at`, its edges along `axes` in that order.
    fn corner(at: Point3, axes: [Vec3; 3]) -> (Vec<Face>, Vec<Edge>) {
        let [x, y, z] = axes;
        let faces = [y, z, x].map(|n| Face::plane(at, -n)).to_vec();
        let edges = axes
            .iter()
            .enumerate()
            .map(|(i, &away)| Edge {
                away,
                radius: 2.0,
                faces: [i, (i + 1) % 3],
            })
            .collect();
        (faces, edges)
    }

    /// At the degree of an equal corner's fill, the opposite corner's and a tilted one's fills are,
    /// number for number, those their own searches make; a mirrored corner, another setback and
    /// another radius are other corners.
    #[test]
    fn a_fill_at_an_equal_corner_s_degree_is_the_one_its_own_search_makes() {
        let k = Kernel::default();
        let setbacks = [3.0; 3];
        let (x, y, z) = (Vec3::X, Vec3::Y, Vec3::Z);
        let shape =
            |c: &(Vec<Face>, Vec<Edge>), s: &[f64]| CornerShape::of(&c.0, &c.1, s, 1.0e-6).unwrap();
        let fills = |(faces, edges): &(Vec<Face>, Vec<Edge>), degree: Option<usize>| {
            let rounds = model_rounds(faces, edges, &setbacks).unwrap();
            let rounds: Vec<Round<'_>> = rounds.iter().map(ModelRound::round).collect();
            let searched = fill_hole(&k, faces, &rounds, 1, 1.0e-8).unwrap();
            let mut probe = Probe {
                fill: true,
                degree: degree.or(Some(searched.degree)),
                ..Probe::default()
            };
            let mut stats = FillStats::default();
            let known =
                fill_hole_probe(&k, faces, &rounds, 1.0e-8, &mut probe, &mut stats).unwrap();
            assert_eq!(stats.solves, 1);
            assert_eq!(format!("{known:?}"), format!("{searched:?}"));
            searched.degree
        };
        let first = corner(Point3::ZERO, [x, y, z]);
        let (from, degree) = (shape(&first, &setbacks), fills(&first, None));
        let (c, s) = (0.8, 0.6);
        let far = Point3::new(40.0, 30.0, 20.0);
        for axes in [[-y, x, z], [-x, y, -z], [x * c + y * s, y * c - x * s, z]] {
            let there = corner(far, axes);
            assert!(from.same_as(&shape(&there, &setbacks)), "{axes:?}");
            fills(&there, Some(degree));
        }
        assert!(!from.same_as(&shape(&corner(far, [y, x, z]), &setbacks)));
        assert!(!from.same_as(&shape(&first, &[3.0, 3.0, 3.5])));
        let mut wider = first.clone();
        wider.1[0].radius = 2.5;
        assert!(!from.same_as(&shape(&wider, &setbacks)));
    }
}
