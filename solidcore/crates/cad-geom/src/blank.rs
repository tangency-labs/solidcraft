//! The directions a blank is measured in, and the planes its features are drawn on: what places a
//! pocket, hole or boss read off a body ([`crate::peel`]) on the part it is put back on.

use cad_values::{Plane, Vec3};

use crate::symmetry::MirrorPlane;
use crate::turned::{Axis, Shape};
use crate::vec_geom::Vec3Geom;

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
    /// From each side of the blank, within `angle` (radians), its own directions run to the right
    /// and up.
    #[must_use]
    pub fn sheet(&self, out: Vec3, way: Vec3, at: f64, angle: f64) -> Plane {
        let [x, y, d] = self.axes;
        let sides = [
            (d, x, y),
            (d * -1.0, y, x),
            (x, y, d),
            (x * -1.0, d, y),
            (y, d, x),
            (y * -1.0, x, d),
        ];
        let known = sides.into_iter().find(|(n, ..)| one_way(*n, out, angle));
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

/// Whether two unit directions are one within `angle` (radians).
#[must_use]
pub fn one_way(a: Vec3, b: Vec3, angle: f64) -> bool {
    a.dot(b) > 0.0 && parallel(a, b, angle)
}

/// Whether two unit directions run along one line within `angle` (radians).
#[must_use]
pub fn parallel(a: Vec3, b: Vec3, angle: f64) -> bool {
    a.cross(b).len() <= angle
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

/// An outer cylinder over a bore, seen towards where the bore opens: how far its places are from
/// the blank's origin that way.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Crest {
    /// The highest one over the bore.
    pub at: f64,
    /// Where the bore's own axis meets it.
    pub enters: f64,
    /// The cylinder's axis, where that lies square to the bore's.
    pub axis: Option<f64>,
}

/// Where `round` is over a bore of `radius` about `bore`, which runs along `out`. Of one that lies
/// square to it, within `angle` (radians), the highest place is its outermost line, whether the
/// bore meets that or not. `None` where the axis passes it by.
#[must_use]
pub fn crest(
    blank: &Blank,
    round: &Shape,
    bore: &Axis,
    radius: f64,
    out: Vec3,
    angle: f64,
) -> Option<Crest> {
    let Shape::Cylinder {
        origin,
        axis,
        radius: wide,
        outward: true,
    } = *round
    else {
        return None;
    };
    // From the axis, `u` up its slope and `v` to the side, the surface is as high as
    // (u |cos| + √(wide² - v²)) / sin.
    let along = axis.dot(out);
    let square = along.abs() <= angle;
    let slope = (axis - out * along) * if along < 0.0 { -1.0 } else { 1.0 };
    let (sin, up) = (slope.len(), slope.normalized()?);
    let side = out.cross(up);
    let from = bore.origin - origin;
    let (u, v) = (from.dot(up), from.dot(side));
    if v.abs() > wide {
        return None;
    }
    let cos = if square { 0.0 } else { along.abs() };
    let round = |r: f64, x: f64| (r * r - x * x).max(0.0).sqrt();
    let level = blank.along(origin, out);
    let enters = level + (u * cos + round(wide, v)) / sin;
    if square {
        return Some(Crest {
            at: level + wide,
            enters,
            axis: Some(level),
        });
    }
    // Over the bore it is highest on its edge, where u is greatest.
    let high = |x: f64| ((u + round(radius, x - v)) * cos + round(wide, x)) / sin;
    let (mut low, mut top) = ((v - radius).max(-wide), (v + radius).min(wide));
    // Both roots curve down, and so does their sum: it has one highest place.
    for _ in 0..200 {
        let third = (top - low) / 3.0;
        if high(low + third) < high(top - third) {
            low += third;
        } else {
            top -= third;
        }
    }
    Some(Crest {
        at: level + high(0.5 * (low + top)),
        enters,
        axis: None,
    })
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
    use crate::det::DetMath;
    use crate::plane_geom::PlaneGeom;
    use crate::vec_geom::Vec2Geom;
    use cad_values::Vec2;
    use std::f64::consts::TAU;

    const X: Vec3 = Vec3::new(1.0, 0.0, 0.0);
    const Y: Vec3 = Vec3::new(0.0, 1.0, 0.0);
    const Z: Vec3 = Vec3::new(0.0, 0.0, 1.0);
    const NEAR: f64 = 1e-6;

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
            let sheet = b.sheet(out, way, 3.0, NEAR);
            assert!(sheet.normal().dist(out) < 1e-12, "{out:?}");
            assert!(
                b.axes.iter().any(|a| one_way(*a, sheet.x, NEAR))
                    && b.axes.iter().any(|a| one_way(*a, sheet.y, NEAR)),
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
        let sheet = b.sheet(out, out, 1.0, NEAR);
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
            middle.origin.dist(Vec3::new(7.0, 7.0, 7.0)) < 1e-12
                && one_way(middle.direction, Z, NEAR)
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

    /// A direction a hundred-thousandth off is another: over two metres that is 0.02 mm.
    #[test]
    fn a_slightly_tilted_direction_is_kept() {
        let (sin, cos) = 1e-5_f64.det_sin_cos();
        let out = Vec3::new(sin, 0.0, cos);
        assert!(!one_way(Z, out, NEAR) && !one_way(Z, Z * -1.0, NEAR) && one_way(Z, Z, NEAR));
        let b = blank();
        assert!(b.sheet(out, out, 0.0, NEAR).normal().dist(out) < 1e-12);
        assert!(b.sheet(Z, Z, 0.0, NEAR).normal().dist(Z) < 1e-12);
        // Of a fitted body it is the blank's own, to the right and up as before.
        let fitted = b.sheet(out, out, 0.0, 1e-3);
        assert!(one_way(Z, out, 1e-3) && fitted.x == X && fitted.y == Y);
    }

    /// Ø20 along x with a bore of R 2 through its axis, straight down and leaning by 30° along x:
    /// then the surface is highest on the uphill side, at (2 sin 30° + 10) / cos 30° along it.
    #[test]
    fn a_round_face_is_highest_over_the_bore_wherever_its_axis_is_given() {
        let b = Blank::on(&Plane {
            origin: Vec3::ZERO,
            x: X,
            y: Y,
        });
        let round = |at: f64| Shape::Cylinder {
            origin: X * at,
            axis: X,
            radius: 10.0,
            outward: true,
        };
        let (sin, cos) = 30.0_f64.to_radians().det_sin_cos();
        for at in [0.0, -70.0, 400.0] {
            let bore = Axis::new(Vec3::ZERO, Z).unwrap();
            let straight = crest(&b, &round(at), &bore, 2.0, Z, NEAR).unwrap();
            assert!((straight.at - 10.0).abs() < 1e-12 && straight.axis == Some(0.0));
            assert!((straight.enters - 10.0).abs() < 1e-12);
            let out = Vec3::new(sin, 0.0, cos);
            let bore = Axis::new(out * 15.0, out).unwrap();
            let leaning = crest(&b, &round(at), &bore, 2.0, out, NEAR).unwrap();
            let high = (2.0 * sin + 10.0) / cos;
            assert!((leaning.at - high).abs() < 1e-9, "{at}: {leaning:?}");
            assert_eq!(leaning.axis, None);
            assert!((leaning.enters - 10.0 / cos).abs() < 1e-9, "{leaning:?}");
            // 6 to the side the axis meets it at √(10² - 6²) = 8, and 11 to the side nowhere.
            let beside = |y: f64| Axis::new(Vec3::new(0.0, y, 3.0), Z).unwrap();
            let found = crest(&b, &round(at), &beside(6.0), 2.0, Z, NEAR).unwrap();
            assert!((found.enters - 8.0).abs() < 1e-12 && (found.at - 10.0).abs() < 1e-12);
            assert_eq!(crest(&b, &round(at), &beside(11.0), 2.0, Z, NEAR), None);
        }
        // Off to the side it is highest on the bore's edge: nowhere over it is higher.
        let out = Vec3::new(sin, 0.0, cos);
        let bore = Axis::new(Y * 5.0, out).unwrap();
        let found = crest(&b, &round(0.0), &bore, 2.0, out, NEAR).unwrap().at;
        let side = out.cross(Y);
        let over = |k: i32, r: f64| {
            let (s, c) = (f64::from(k) * 1e-3 * TAU).det_sin_cos();
            let p = Y * (5.0 + r * s) + side * (r * c);
            // Up to y² + z² = 100.
            ((100.0 - p.y * p.y).sqrt() - p.z) / out.z
        };
        let most = (0..1000)
            .flat_map(|k| [over(k, 2.0), over(k, 1.9), over(k, 1.0)])
            .fold(0.0, f64::max);
        assert!((found - most).abs() < 1e-5, "{found} {most}");
    }

    #[test]
    fn a_direction_given_has_any_length() {
        assert!(is_given(Z, Z * 7.0) && !is_given(Z, Z * -7.0) && !is_given(Z, X));
        assert!((sense(X, X * -1.0) + 1.0).abs() < 1e-12 && parallel(X, X * -1.0, NEAR));
    }

    /// A cone's axis runs from its apex to its edge, however it was given.
    #[test]
    fn a_cone_opens_to_its_edge() {
        let rim = [Vec3::new(1.0, 0.0, 1.0), Vec3::new(-1.0, 0.0, 1.0)];
        for given in [Z, Z * -1.0] {
            let Shape::Cone { axis, .. } = cone_to(Vec3::ZERO, given, 0.5, &rim) else {
                panic!("a cone")
            };
            assert!(one_way(axis, Z, NEAR));
        }
    }
}
