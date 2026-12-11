//! A drawing view's line of sight and its turn in the paper plane, from the view's paper basis.
//! The basis is paper x and paper y; the view looks along `y × x`.

use cad_values::Vec3;

use crate::det;
use crate::vec_geom::Vec3Geom;

/// Two unit sight directions closer than this (one minus their dot product) are the same view.
const SAME_SIGHT: f64 = 1e-6;

/// The direction a paper basis `(x, y)` looks along: `y × x`.
#[must_use]
pub fn paper_sight(x: Vec3, y: Vec3) -> Vec3 {
    y.cross(x)
}

/// Sight direction and `up` for paper basis `(x, y)` turned anticlockwise by an angle whose sine
/// and cosine are `sin` and `cos`. `up` is `x sin + y cos`, which is paper y at a turn of zero.
#[must_use]
pub fn turned_looking(x: Vec3, y: Vec3, sin: f64, cos: f64) -> (Vec3, Vec3) {
    (paper_sight(x, y), x * sin + y * cos)
}

/// Whether `a` and `b` are the same sight direction.
#[must_use]
pub fn same_sight(a: Vec3, b: Vec3) -> bool {
    a.dot(b) > 1.0 - SAME_SIGHT
}

/// Anticlockwise degrees of paper `y` measured in the basis `(base_x, base_y)`.
#[must_use]
pub fn in_plane_degrees(y: Vec3, base_x: Vec3, base_y: Vec3) -> f64 {
    det::atan2(y.dot(base_x), y.dot(base_y)).to_degrees()
}

#[cfg(test)]
mod tests {
    use cad_values::Vec3;

    use super::{in_plane_degrees, paper_sight, same_sight, turned_looking};

    #[test]
    fn a_quarter_turn_of_the_front_basis_looks_along_y_with_x_up() {
        let (direction, up) = turned_looking(Vec3::X, Vec3::Z, 1.0, 0.0);
        assert_eq!(direction, Vec3::Y);
        assert_eq!(up, Vec3::X);
        assert!(same_sight(paper_sight(Vec3::X, Vec3::Z), direction));
        assert!(!same_sight(direction, Vec3::Z));
        assert_eq!(in_plane_degrees(up, Vec3::X, Vec3::Z), 90.0);

        let (direction, up) = turned_looking(Vec3::X, Vec3::Z, 0.0, 1.0);
        assert_eq!(direction, Vec3::Y);
        assert_eq!(up, Vec3::Z);
        assert_eq!(in_plane_degrees(up, Vec3::X, Vec3::Z), 0.0);
    }
}
