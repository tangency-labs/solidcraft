//! A run over a face of any form, by places on it: the plane a section stands in at each, square to the run, how far the run turns, and
//! the round of a cap whose rim lies on the face.

use cad_values::{Plane, Vec3};

use crate::det::DetMath;
use crate::vec_geom::Vec3Geom;

/// A place on a face, and the unit direction out of the face there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    /// Where it is.
    pub at: Vec3,
    /// The way out of the face.
    pub out: Vec3,
}

impl Place {
    /// The unit direction in which the face goes on here in the plane through `line` and `way`, to the side of `way`. `None` where the face
    /// lies along `line`.
    #[must_use]
    pub fn along(&self, line: Vec3, way: Vec3) -> Option<Vec3> {
        let on = line.cross(way).cross(self.out).normalized()?;
        Some(if on.dot(way) < 0.0 {
            on * -1.0
        } else {
            on
        })
    }

    /// The plane square to the run that goes on along `along` here: y the way `up` (out of the face or into it), x square to both.
    #[must_use]
    pub fn section(&self, along: Vec3, up: Vec3) -> Plane {
        Plane {
            origin: self.at,
            x: up.cross(along),
            y: up,
        }
    }

    /// How far `p` lies under this place, along the way into the face.
    #[must_use]
    pub fn under(&self, p: Vec3) -> f64 {
        (self.at - p).dot(self.out)
    }
}

/// How far a run through `places` turns up and down and to its sides, all together (rad).
#[must_use]
pub fn turn(places: &[Place]) -> f64 {
    let between = |a: Vec3, b: Vec3| a.cross(b).len().det_atan2(a.dot(b));
    places
        .iter()
        .zip(places.iter().skip(1))
        .map(|(one, next)| between(one.out, next.out))
        .sum()
}

/// The radius of the round of a cap `h` high in the middle, its rim `half` out where the face has fallen by `drop` (risen: less than 0).
/// `None` where the face has risen to its top or past its side.
#[must_use]
pub fn cap(half: f64, h: f64, drop: f64) -> Option<f64> {
    let high = h + drop;
    let ball = (half * half + high * high) / (2.0 * high);
    (high > 0.0 && high < ball).then_some(ball)
}

#[cfg(test)]
mod tests {
    use super::*;

    const X: Vec3 = Vec3::new(1.0, 0.0, 0.0);
    const Z: Vec3 = Vec3::new(0.0, 0.0, 1.0);

    /// On a ball of 5 the place 3 along and 4 up looks out at 0.6, 0.8: the run goes on down at 0.8, -0.6. From the top it has turned
    /// by 0.6435 (3-4-5).
    #[test]
    fn a_run_over_a_ball() {
        let place = |at: Vec3, out: Vec3| Place { at, out };
        let top = place(Vec3::new(0.0, 0.0, 5.0), Z);
        let side = place(Vec3::new(3.0, 0.0, 4.0), Vec3::new(0.6, 0.0, 0.8));
        assert_eq!(top.along(Z, X), Some(X));
        let on = side.along(Z, X).unwrap();
        assert!((on - Vec3::new(0.8, 0.0, -0.6)).len() < 1e-12);
        let plane = side.section(on, side.out);
        assert!((plane.x - Vec3::new(0.0, 1.0, 0.0)).len() < 1e-12);
        assert!((plane.x.cross(plane.y) - on).len() < 1e-12);
        assert!((top.under(side.at) - 1.0).abs() < 1e-12);
        assert!((turn(&[top, side]) - 3.0_f64.det_atan2(4.0)).abs() < 1e-12);
        assert_eq!(top.along(Z, Vec3::new(0.0, 0.0, 0.0)), None);
    }

    /// 3 out and 1 high: a round of (9 + 1) / 2 = 5; where the face has fallen by 1 more, (9 + 4) / 4 = 3.25.
    #[test]
    fn the_round_of_a_cap() {
        assert!((cap(3.0, 1.0, 0.0).unwrap() - 5.0).abs() < 1e-12);
        assert!((cap(3.0, 1.0, 1.0).unwrap() - 3.25).abs() < 1e-12);
        assert_eq!(cap(3.0, 1.0, -1.0), None);
        assert_eq!(cap(3.0, 1.0, 2.5), None);
    }
}
