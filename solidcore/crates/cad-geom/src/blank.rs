//! The directions a blank is measured in, and the planes its features are drawn on: what places a
//! pocket, hole or boss read off a body ([`crate::peel`]) on the part it is put back on.

use cad_values::{Plane, Vec3};

use crate::symmetry::MirrorPlane;
use crate::turned::{Axis, Shape};
use crate::vec_geom::Vec3Geom;

/// Directions this close are one (the cross product of two unit ones).
const ONE_WAY: f64 = 1e-9;

/// The corner a blank is measured from, or the middle of its first end, and its directions.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Blank {
    /// Where its measures start.
    pub origin: Vec3,
    /// Across it, up it and along it.
    pub axes: [Vec3; 3],
}

impl Blank {
    /// One whose outline is drawn on `plane`, and that runs along its normal.
    #[must_use]
    pub fn on(plane: &Plane) -> Blank {
        Blank {
            origin: plane.origin,
            axes: [plane.x, plane.y, plane.x.cross(plane.y)],
        }
    }

    /// One turned about the y axis of the plane its section is drawn on.
    #[must_use]
    pub fn about(section: &Plane) -> Blank {
        Blank {
            origin: section.origin,
            axes: [section.x, section.y.cross(section.x), section.y],
        }
    }

    /// The same directions from the lowest corner of the box about `points` along them.
    #[must_use]
    pub fn from_low(mut self, points: &[Vec3]) -> Blank {
        let low = self.axes.map(|a| {
            points
                .iter()
                .map(|p| p.dot(a))
                .fold(f64::INFINITY, f64::min)
        });
        if low.iter().all(|l| l.is_finite()) {
            let [x, y, z] = self.axes;
            self.origin = x * low[0] + y * low[1] + z * low[2];
        }
        self
    }

    /// Its own direction that a flat face with this `normal` is square to.
    #[must_use]
    pub fn square_to(&self, normal: Vec3) -> Option<Vec3> {
        self.axes
            .into_iter()
            .find(|a| a.cross(normal).len() <= 1e-6)
    }

    /// The line along it through the middle of its first end, which is `size` across and up.
    #[must_use]
    pub fn middle(&self, size: [f64; 2]) -> Option<Axis> {
        let [x, y, d] = self.axes;
        Axis::new(self.origin + x * (size[0] / 2.0) + y * (size[1] / 2.0), d)
    }

    /// The plane square to its direction `way` halfway from its origin to `size` along it.
    #[must_use]
    pub fn halfway(&self, way: Vec3, size: f64) -> Option<MirrorPlane> {
        MirrorPlane::through(self.origin + way * (size / 2.0), way)
    }

    /// How far `p` is from its origin along `way`.
    #[must_use]
    pub fn along(&self, p: Vec3, way: Vec3) -> f64 {
        (p - self.origin).dot(way)
    }

    /// Where its origin is along `way`, from the design's.
    #[must_use]
    pub fn zero(&self, way: Vec3) -> f64 {
        self.origin.dot(way)
    }

    /// The plane `at` from its origin along `way`, seen from `out`, one way or the other along it.
    /// From each side of the blank its own directions run to the right and up.
    #[must_use]
    pub fn sheet(&self, out: Vec3, way: Vec3, at: f64) -> Plane {
        let [x, y, d] = self.axes;
        let sides = [
            (d, x, y),
            (d * -1.0, y, x),
            (x, y, d),
            (x * -1.0, d, y),
            (y, d, x),
            (y * -1.0, x, d),
        ];
        let known = sides.into_iter().find(|(n, ..)| one_way(*n, out));
        let (x, y) = known.map_or_else(
            || {
                let x = d.cross(out).normalized().unwrap_or_else(|| out.any_perp());
                (x, out.cross(x))
            },
            |(_, x, y)| (x, y),
        );
        Plane {
            origin: self.origin + way * at,
            x,
            y,
        }
    }
}

/// Whether two unit directions are one.
#[must_use]
pub fn one_way(a: Vec3, b: Vec3) -> bool {
    a.dot(b) > 1.0 - ONE_WAY
}

/// Whether two unit directions run along one line.
#[must_use]
pub fn parallel(a: Vec3, b: Vec3) -> bool {
    a.cross(b).len() <= ONE_WAY
}

/// 1 where `a` runs more the way `b` does than against it, else −1.
#[must_use]
pub fn sense(a: Vec3, b: Vec3) -> f64 {
    if a.dot(b) > 0.0 { 1.0 } else { -1.0 }
}

/// Whether a unit `normal` is the direction `given`, of any length, as a person gives it.
#[must_use]
pub fn is_given(normal: Vec3, given: Vec3) -> bool {
    normal.cross(given).len() <= 1e-6 * given.len() && normal.dot(given) > 0.0
}

/// How far from its first `origin` a cylinder's outermost line towards `out` is, and its axis.
#[must_use]
pub fn crest(blank: &Blank, round: &Shape, out: Vec3) -> Option<[f64; 2]> {
    match *round {
        Shape::Cylinder {
            origin,
            radius,
            outward: true,
            ..
        } => {
            let axis = blank.along(origin, out);
            Some([axis + radius, axis])
        }
        _ => None,
    }
}

/// Whether `round` is an outer cylinder about `axis` wider than `radius`, within `tol` of it and
/// `angle` (radians).
#[must_use]
pub fn is_round_it(round: &Shape, axis: &Axis, radius: f64, tol: f64, angle: f64) -> bool {
    match *round {
        Shape::Cylinder {
            origin,
            axis: d,
            radius: r,
            outward: true,
        } => r > radius && axis.holds(origin, d, tol, angle),
        _ => false,
    }
}

/// A cone by its apex and half-angle whose axis runs to where its edges are, whichever way `axis`
/// was given; its material on the inside.
#[must_use]
pub fn cone_to(apex: Vec3, axis: Vec3, half_angle: f64, rim: &[Vec3]) -> Shape {
    let ahead: f64 = rim.iter().map(|p| (*p - apex).dot(axis)).sum();
    Shape::Cone {
        apex,
        axis: if ahead < 0.0 { axis * -1.0 } else { axis },
        half_angle: half_angle.abs(),
        outward: true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plane_geom::PlaneGeom;
    use crate::vec_geom::Vec2Geom;
    use cad_values::Vec2;

    const X: Vec3 = Vec3::new(1.0, 0.0, 0.0);
    const Y: Vec3 = Vec3::new(0.0, 1.0, 0.0);
    const Z: Vec3 = Vec3::new(0.0, 0.0, 1.0);

    fn blank() -> Blank {
        Blank::on(&Plane {
            origin: Vec3::new(5.0, 6.0, 7.0),
            x: X,
            y: Y,
        })
    }

    /// Whichever side it is drawn from, the plane faces that side and its directions are the
    /// blank's, so that a place on it is a distance from the blank's corner.
    #[test]
    fn a_sheet_faces_the_side_it_is_drawn_from() {
        let b = blank();
        for out in [X, Y, Z, X * -1.0, Y * -1.0, Z * -1.0] {
            let way = Vec3::new(out.x.abs(), out.y.abs(), out.z.abs());
            let sheet = b.sheet(out, way, 3.0);
            assert!(sheet.normal().dist(out) < 1e-12, "{out:?}");
            assert!(
                b.axes.iter().any(|a| one_way(*a, sheet.x))
                    && b.axes.iter().any(|a| one_way(*a, sheet.y)),
                "{out:?}"
            );
            let p = b.origin + way * 3.0 + sheet.x * 2.0 + sheet.y * 4.0;
            assert!(
                sheet.to_local(p).dist(Vec2::new(2.0, 4.0)) < 1e-12,
                "{out:?}"
            );
            assert!((b.along(p, way) - 3.0).abs() < 1e-12, "{out:?}");
        }
        // Across a corner: square to the direction, and level with the blank.
        let out = Vec3::new(1.0, 1.0, 0.0).normalized().unwrap();
        let sheet = b.sheet(out, out, 1.0);
        assert!(sheet.normal().dist(out) < 1e-12 && sheet.x.dot(Z).abs() < 1e-12);
    }

    #[test]
    fn a_turned_blank_runs_along_its_axis() {
        let b = Blank::about(&Plane {
            origin: Vec3::ZERO,
            x: X,
            y: Z,
        });
        assert!(b.axes[2].dist(Z) < 1e-12 && b.axes[0].cross(b.axes[1]).dist(Z) < 1e-12);
        let middle = blank().middle([4.0, 2.0]).unwrap();
        assert!(
            middle.origin.dist(Vec3::new(7.0, 7.0, 7.0)) < 1e-12 && one_way(middle.direction, Z)
        );
        let half = blank().halfway(Y, 2.0).unwrap();
        assert!(
            half.reflect(Vec3::new(1.0, 6.0, 0.0))
                .dist(Vec3::new(1.0, 8.0, 0.0))
                < 1e-12
        );
        assert_eq!(b.square_to(Z * -1.0), Some(Z));
        assert_eq!(b.square_to(Vec3::new(0.6, 0.0, 0.8)), None);
    }

    #[test]
    fn its_measures_start_at_its_lowest_corner() {
        let b = blank().from_low(&[Vec3::new(3.0, 9.0, 1.0), Vec3::new(4.0, 2.0, 8.0)]);
        assert!(b.origin.dist(Vec3::new(3.0, 2.0, 1.0)) < 1e-12);
        // Of nothing, it stays where it was.
        assert_eq!(blank().from_low(&[]), blank());
    }

    #[test]
    fn a_direction_given_has_any_length() {
        assert!(is_given(Z, Z * 7.0) && !is_given(Z, Z * -7.0) && !is_given(Z, X));
        assert!((sense(X, X * -1.0) + 1.0).abs() < 1e-12 && parallel(X, X * -1.0));
    }

    /// A cone's axis runs from its apex to its edge, however it was given.
    #[test]
    fn a_cone_opens_to_its_edge() {
        let rim = [Vec3::new(1.0, 0.0, 1.0), Vec3::new(-1.0, 0.0, 1.0)];
        for given in [Z, Z * -1.0] {
            let Shape::Cone { axis, .. } = cone_to(Vec3::ZERO, given, 0.5, &rim) else {
                panic!("a cone")
            };
            assert!(one_way(axis, Z));
        }
    }
}
