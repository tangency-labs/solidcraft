//! Where two triangles cross, and the points behind both of them there. Triangles that stand a
//! little off the faces they are of cannot tell two bodies that overlap from two that only touch;
//! a point found inside both bodies can, and beside a crossing is where to look for one.

use cad_values::Vec3;

use crate::retained_triangle::triangle_unit_normal;
use crate::vec_geom::Vec3Geom as _;

/// The sine of the angle between two triangles' planes from which on they count as one direction:
/// the line the planes meet in is then not known.
const ALONG: f64 = 1e-6;

/// The stretch two triangles cross in: a part of the line their planes meet in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TriangleCrossing {
    /// Its middle, inside both triangles.
    pub middle: Vec3,
    /// How long it is, above 0.
    pub length: f64,
    /// From `middle` to the point one unit behind both planes.
    inward: Vec3,
}

impl TriangleCrossing {
    /// The point beside the middle that lies `depth` behind both triangles, each seen from the
    /// side its corners run counter-clockwise on (the outer one of a closed mesh).
    #[must_use]
    pub fn behind(&self, depth: f64) -> Vec3 {
        self.middle + self.inward * depth
    }

    /// The point beside the middle that lies behind the faces of both bodies there: deeper than
    /// the triangles of either stand `off` them, and than what either is `known` to besides.
    #[must_use]
    pub fn behind_faces(&self, off: [f64; 2], known: [f64; 2]) -> Vec3 {
        let ([off_a, off_b], [known_a, known_b]) = (off, known);
        self.behind((off_a + known_a).max(off_b + known_b))
    }
}

/// The stretch in which `a` and `b` cross. `None` where neither goes through the other, where they
/// only touch (a corner or an edge of one on the other), and where they lie along each other.
#[must_use]
pub fn triangle_crossing(a: [Vec3; 3], b: [Vec3; 3]) -> Option<TriangleCrossing> {
    let (na, nb) = (triangle_unit_normal(a)?, triangle_unit_normal(b)?);
    let line = na.cross(nb);
    if line.len() <= ALONG {
        return None;
    }
    let along = line.normalized()?;
    let [p, q] = through_plane(a, b[0], nb)?;
    let [r, s] = through_plane(b, a[0], na)?;
    // Where the four points lie on the line, from `p` on.
    let [end, r, s] = [q, r, s].map(|x| (x - p).dot(along));
    let (from, to) = (end.min(0.0).max(r.min(s)), end.max(0.0).min(r.max(s)));
    let length = to - from;
    // The planes' normals have the sum as their bisector: a unit behind both is this far along it.
    let inward = (na + nb) * (-1.0 / (1.0 + na.dot(nb)));
    (length > 0.0 && length.is_finite()).then(|| TriangleCrossing {
        middle: p + along * f64::midpoint(from, to),
        length,
        inward,
    })
}

/// The two points where the sides of `t` meet the plane through `origin` with the normal `n`.
/// `None` unless `t` has corners on both sides of it.
fn through_plane([a, b, c]: [Vec3; 3], origin: Vec3, n: Vec3) -> Option<[Vec3; 2]> {
    let [ha, hb, hc] = [a, b, c].map(|p| (p - origin).dot(n));
    let either_side = |h: f64, k: f64| (h < 0.0 && k > 0.0) || (h > 0.0 && k < 0.0);
    if !(either_side(ha, hb) || either_side(hb, hc) || either_side(hc, ha)) {
        return None;
    }
    let mut points = Vec::with_capacity(2);
    for (p, h, q, k) in [(a, ha, b, hb), (b, hb, c, hc), (c, hc, a, ha)] {
        if h == 0.0 {
            points.push(p);
        } else if either_side(h, k) {
            points.push(p.lerp(q, h / (h - k)));
        }
    }
    <[Vec3; 2]>::try_from(points).ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tri(corners: [[f64; 3]; 3]) -> [Vec3; 3] {
        corners.map(|[x, y, z]| Vec3::new(x, y, z))
    }

    /// A floor that looks up, and a wall at x = 2 that looks along x, from z = -3 to 3: it meets
    /// the floor from y = 1 to the middle of its side from (5, -3) to (1, 3), y = 3. The floor is
    /// there from y = 0 to 8, so they cross in the wall's 2 mm. A unit behind both is x = 1, z = -1.
    #[test]
    fn a_wall_through_a_floor_by_hand() {
        let floor = tri([[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 10.0, 0.0]]);
        let wall = tri([[2.0, 1.0, -3.0], [2.0, 5.0, -3.0], [2.0, 1.0, 3.0]]);
        for (a, b) in [(floor, wall), (wall, floor)] {
            let c = triangle_crossing(a, b).unwrap();
            assert!((c.length - 2.0).abs() < 1e-12, "{c:?}");
            assert!(c.middle.dist(Vec3::new(2.0, 2.0, 0.0)) < 1e-12, "{c:?}");
            assert!(
                c.behind(1.0).dist(Vec3::new(1.0, 2.0, -1.0)) < 1e-12,
                "{c:?}"
            );
            // The deeper of 0.25 + 0.125 and 0.5 + 0.25.
            let p = c.behind_faces([0.25, 0.5], [0.125, 0.25]);
            assert!(p.dist(Vec3::new(1.25, 2.0, -0.75)) < 1e-12, "{p:?}");
        }
        // Turned over, the floor has its other side behind it.
        let ceiling = [floor[0], floor[2], floor[1]];
        let c = triangle_crossing(ceiling, wall).unwrap();
        assert!(
            c.behind(1.0).dist(Vec3::new(1.0, 2.0, 1.0)) < 1e-12,
            "{c:?}"
        );
    }

    /// Planes at another angle than a right one: the point is as deep behind both all the same.
    /// The slope through the y axis rises 3 for each 4 along x.
    #[test]
    fn the_point_is_as_deep_behind_both() {
        let floor = tri([[-9.0, -9.0, 0.0], [9.0, -9.0, 0.0], [0.0, 9.0, 0.0]]);
        let slope = tri([[-4.0, -1.0, -3.0], [4.0, -1.0, 3.0], [0.0, 2.0, 0.0]]);
        let c = triangle_crossing(floor, slope).unwrap();
        // The slope is on the y axis from y = -1 to 2.
        assert!((c.length - 3.0).abs() < 1e-12, "{c:?}");
        let p = c.behind(0.5) - c.middle;
        let up = Vec3::new(-0.6, 0.0, 0.8);
        assert!(
            (p.z + 0.5).abs() < 1e-12 && (p.dot(up) + 0.5).abs() < 1e-12,
            "{p:?}"
        );
    }

    /// Triangles that only touch, lie in one plane or stay clear do not cross.
    #[test]
    fn a_touch_is_no_crossing() {
        let floor = tri([[0.0, 0.0, 0.0], [10.0, 0.0, 0.0], [0.0, 10.0, 0.0]]);
        for other in [
            // It stands on the floor with a side, and with a corner.
            [[2.0, 1.0, 0.0], [2.0, 3.0, 0.0], [2.0, 1.0, 3.0]],
            [[2.0, 2.0, 0.0], [2.0, 3.0, 3.0], [2.0, 1.0, 3.0]],
            // It lies on it.
            [[1.0, 1.0, 0.0], [3.0, 1.0, 0.0], [1.0, 3.0, 0.0]],
            // It goes through the floor's plane beside the floor.
            [[2.0, 20.0, -3.0], [2.0, 25.0, -3.0], [2.0, 20.0, 3.0]],
            // It has no plane.
            [[1.0, 1.0, -1.0], [1.0, 1.0, -1.0], [1.0, 1.0, 1.0]],
        ] {
            assert_eq!(triangle_crossing(floor, tri(other)), None, "{other:?}");
            assert_eq!(triangle_crossing(tri(other), floor), None, "{other:?}");
        }
    }
}
