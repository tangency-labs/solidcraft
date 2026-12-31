//! The mean of several directions in space.

use cad_values::Vec3;

use crate::vec_geom::Vec3Geom;

/// The unit way of the sum of `normals`. `None` for none, or for ones that cancel out.
#[must_use]
pub fn mean_way(normals: impl IntoIterator<Item = Vec3>) -> Option<Vec3> {
    let sum = normals.into_iter().fold(Vec3::ZERO, |sum, n| sum + n);
    sum.normalized()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_mean_of_directions_is_a_unit_way() {
        assert_eq!(mean_way([Vec3::X * 2.0, Vec3::X]), Some(Vec3::X));
        assert!(mean_way([Vec3::X, -Vec3::X]).is_none());
    }
}
