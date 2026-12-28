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

/// The lower triangular `L` with `L Lᵀ` the covariance `c` (`[xx, xy, xz, yy, yz, zz]`, as
/// [`covariance_of_axes`] gives it): `[xx, yx, yy, zx, zy, zz]`. No number in it is larger than the
/// largest standard deviation along X, Y or Z. Rounded, it still stands for a covariance, which
/// `c`'s own numbers rounded one by one may not. A flat or thin spread leaves a column 0.
#[must_use]
pub fn covariance_factor([xx, xy, xz, yy, yz, zz]: [f64; 6]) -> [f64; 6] {
    // What is left of a variance once the columns before are taken out: rounding alone leaves less
    // than this part of it.
    let left = |of: f64, rest: f64| {
        if rest > of * 1e-15 {
            crate::det::sqrt(rest)
        } else {
            0.0
        }
    };
    let over = |v: f64, by: f64| if by > 0.0 { v / by } else { 0.0 };
    let a = left(xx, xx);
    let (b, d) = (over(xy, a), over(xz, a));
    let c = left(yy, yy - b * b);
    let e = over(yz - b * d, c);
    // Within its row's variance, whatever dividing by a small `c` did to it.
    let most = crate::vector::non_negative_sqrt(zz - d * d);
    let e = e.clamp(-most, most);
    [a, b, c, d, e, left(zz, zz - d * d - e * e)]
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
        // Of any length: the squares of these overflow and underflow.
        for l in [1e200, 1e-200] {
            assert_eq!(quaternion_axes([l, 0.0, 0.0, l]), Some(axes));
        }
        assert!(quaternion_axes([0.0; 4]).is_none());
        assert!(quaternion_axes([f64::NAN, 0.0, 0.0, 1.0]).is_none());
        assert!(quaternion_axes([f64::INFINITY, 0.0, 0.0, 1.0]).is_none());
    }

    #[test]
    fn a_covariances_factor_gives_it_back() {
        let turn = quaternion_axes([0.9, -0.3, 0.5, 0.2]).unwrap();
        // Round, long, flat, a needle, a disc and a line, straight and turned.
        for long in [
            [1.0, 1.0, 1.0],
            [2.0, 3.0, 5.0],
            [100.0, 0.01, 0.01],
            [5.0, 5.0, 0.0],
            [0.0, 7.0, 0.0],
        ] {
            let straight = std::array::from_fn(|k| {
                std::array::from_fn(|i| if i == k { long[k] } else { 0.0 })
            });
            for axes in [
                straight,
                std::array::from_fn(|k| turn[k].map(|v| v * long[k])),
            ] {
                let c = covariance_of_axes(axes);
                let [xx, yx, yy, zx, zy, zz] = covariance_factor(c);
                let back = covariance_of_axes([[xx, yx, zx], [0.0, yy, zy], [0.0, 0.0, zz]]);
                let most = c[0].max(c[3]).max(c[5]);
                for (got, want) in back.iter().zip(c) {
                    assert!(
                        (got - want).abs() <= 1e-12 * most,
                        "{long:?}: {back:?} for {c:?}"
                    );
                }
            }
        }
        assert_eq!(covariance_factor([0.0; 6]), [0.0; 6]);
    }
}
