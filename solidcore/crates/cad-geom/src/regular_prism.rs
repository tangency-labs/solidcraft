//! A regular prism's numbers: the corners of its outline, how much smaller or larger a lean of
//! its sides makes its top, and the map that leans it to one side with its base and top level.

use cad_values::{Vec2, Vec3};

use crate::affine;
use crate::det::DetMath;

/// The corners of the regular polygon of `sides` corners at `radius` round the origin, the first
/// one on the x axis, counter-clockwise.
#[must_use]
pub fn outline(sides: usize, radius: f64) -> Vec<Vec2> {
    let step = std::f64::consts::TAU / sides as f64;
    (0..sides)
        .map(|k| {
            let (sin, cos) = (step * k as f64).det_sin_cos();
            Vec2::new(radius * cos, radius * sin)
        })
        .collect()
}

/// The size of the top against the base of a prism `height` high on [`outline`], whose sides lean
/// out by `taper` (radians; negative leans them in): zero or below where they meet before the top.
#[must_use]
pub fn top_scale(sides: usize, radius: f64, height: f64, taper: f64) -> f64 {
    // From the centre to the middle of a side, at the base and at the top.
    let across = radius * (std::f64::consts::PI / sides as f64).det_cos();
    (across + height * taper.det_tan()) / across
}

/// The map that puts a prism, built straight up the z axis from the origin, on the frame
/// `[x, y, up]` at `centre` with the line through its centres leaning from `up` by `tilt` towards
/// `towards`, an angle from `x` to `y` (radians). It slides each level across by its height, so
/// the base and the top stay level, flat sides stay flat and the volume stays the same.
#[must_use]
pub fn leaning([x, y, up]: [Vec3; 3], centre: Vec3, tilt: f64, towards: f64) -> affine::Matrix {
    let (sin, cos) = towards.det_sin_cos();
    let along = up + (x * cos + y * sin) * tilt.det_tan();
    affine::from_axes([x, y, along].map(Into::into), centre.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(got: [f64; 3], want: [f64; 3]) {
        assert!(
            got.iter().zip(want).all(|(g, w)| (g - w).abs() < 1e-12),
            "{got:?}, by hand {want:?}"
        );
    }

    #[test]
    fn an_outline_starts_on_x_and_runs_counter_clockwise() {
        let half = 0.5 * 3.0_f64.sqrt();
        let want = [
            [1.0, 0.0],
            [0.5, half],
            [-0.5, half],
            [-1.0, 0.0],
            [-0.5, -half],
            [0.5, -half],
        ];
        let got = outline(6, 10.0);
        assert_eq!(got.len(), 6);
        for (g, [x, y]) in got.iter().zip(want) {
            near([g.x, g.y, 0.0], [10.0 * x, 10.0 * y, 0.0]);
        }
    }

    #[test]
    fn a_top_follows_the_lean_of_its_sides() {
        // A square whose sides are 1 from its centre, leaning 45 deg over a height of 0.5.
        let (radius, eighth) = (2.0_f64.sqrt(), std::f64::consts::FRAC_PI_4);
        for (taper, want) in [(0.0, 1.0), (eighth, 1.5), (-eighth, 0.5)] {
            let got = top_scale(4, radius, 0.5, taper);
            assert!((got - want).abs() < 1e-12, "{taper}: {got}");
        }
        assert!(top_scale(4, radius, 1.5, -eighth) < 0.0);
    }

    #[test]
    fn a_leaning_prism_keeps_its_levels() {
        let axes = [Vec3::X, Vec3::Y, Vec3::Z];
        let (eighth, quarter) = (std::f64::consts::FRAC_PI_4, std::f64::consts::FRAC_PI_2);
        let m = leaning(axes, Vec3::new(3.0, -2.0, 1.0), eighth, quarter);
        near(affine::apply_point(&m, [1.0, 0.0, 0.0]), [4.0, -2.0, 1.0]);
        near(affine::apply_point(&m, [1.0, 0.0, 6.0]), [4.0, 4.0, 7.0]);
        assert!((affine::linear_determinant(&m) - 1.0).abs() < 1e-12);
        // On a frame that stands on its side, the height runs along that frame's own up.
        let m = leaning([Vec3::Y, Vec3::Z, Vec3::X], Vec3::ZERO, eighth, 0.0);
        near(affine::apply_point(&m, [0.0, 0.0, 6.0]), [6.0, 6.0, 0.0]);
    }
}
