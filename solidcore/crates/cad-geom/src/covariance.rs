//! The covariance of a spread of points known by its axes, as a Gaussian ellipsoid is.

/// The covariance `[xx, xy, xz, yy, yz, zz]` of a Gaussian spread whose independent axes are
/// `axes`, each as long as the standard deviation along it. The axes may be in any order and need
/// not be square to each other: a sheared spread is one too.
#[must_use]
pub fn covariance_of_axes(axes: [[f64; 3]; 3]) -> [f64; 6] {
    let mut out = [0.0; 6];
    for [x, y, z] in axes {
        for (sum, v) in out
            .iter_mut()
            .zip([x * x, x * y, x * z, y * y, y * z, z * z])
        {
            *sum += v;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::affine::quaternion_axes;

    #[test]
    fn a_turned_spread_has_the_covariance_of_its_turned_axes() {
        // 2, 3 and 5 along X, Y and Z: the squares, and nothing between the axes.
        let straight = covariance_of_axes([[2.0, 0.0, 0.0], [0.0, 3.0, 0.0], [0.0, 0.0, 5.0]]);
        assert_eq!(straight, [4.0, 0.0, 0.0, 9.0, 0.0, 25.0]);
        // A quarter turn about Z, by a quaternion that is not unit, swaps X and Y.
        let axes = quaternion_axes([3.0, 0.0, 0.0, 3.0]).unwrap();
        let long = [2.0, 3.0, 5.0];
        let turned = covariance_of_axes(std::array::from_fn(|k| axes[k].map(|v| v * long[k])));
        for (got, want) in turned.iter().zip([9.0, 0.0, 0.0, 4.0, 0.0, 25.0]) {
            assert!((got - want).abs() < 1e-12, "{turned:?}");
        }
        assert!(quaternion_axes([0.0; 4]).is_none());
        assert!(quaternion_axes([f64::NAN, 0.0, 0.0, 1.0]).is_none());
    }
}
