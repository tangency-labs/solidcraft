//! The face of a bead in a corner that bulges out over the straight line between its toes: how
//! steeply it leaves the two sides of the corner.

use cad_values::Vec3;

use crate::det::DetMath;
use crate::vec_geom::Vec3Geom;

/// The angle (radians), through the open air, between each side of a corner and the face of a bead at
/// its toe there. The sides meet at `angle` (radians) and the bead reaches `legs` along them. The face
/// is one arc `height` over the chord from toe to toe (`share` 1), or an arc of that height over each
/// half of it (`share` 0.5). A right angle: the face stands square on that side. `None` where the legs
/// span no chord.
#[must_use]
pub fn toe_angles(legs: [f64; 2], angle: f64, height: f64, share: f64) -> Option<[f64; 2]> {
    let ([a, b], (sin, cos)) = (legs, angle.det_sin_cos());
    let half = 0.5 * share * (a * a + b * b - 2.0 * a * b * cos).max(0.0).sqrt();
    if half.is_nan() || half <= 0.0 {
        return None;
    }
    // an arc leaves its chord at twice the angle its middle is seen under
    let rise = 2.0 * (height / half).det_atan();
    let leans = [
        (b * sin).det_atan2(a - b * cos),
        (a * sin).det_atan2(b - a * cos),
    ];
    Some(leans.map(|lean| std::f64::consts::PI - lean - rise))
}

/// How much nearer the line between the ends of two equal legs, along two sides of a corner with
/// the outward unit normals `n` and `m`, lies to the point `up` from the corner along one side than
/// to the corner itself: `up` cos(angle / 2).
#[must_use]
pub fn chord_nearer(n: Vec3, m: Vec3, up: f64) -> f64 {
    up * (0.5 * (1.0 - n.dot(m))).max(0.0).sqrt()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A square corner, legs 6 (the chord 6 √2 at 45°), 1 high: 135° - 2 atan(1 / (3 √2)) = 108.475°; an
    /// arc of 1 over each half: 135° - 2 atan(2 / (3 √2)) = 84.52°. Square on the sides at
    /// 3 √2 tan 22.5°. Legs 3 and 4 with a flat face: 180° less the angles of the 3-4-5 triangle.
    #[test]
    fn a_crowned_face_leaves_its_sides_at_the_angle_worked_out_by_hand() {
        let right = std::f64::consts::FRAC_PI_2;
        let at = |legs, height, share| {
            toe_angles(legs, right, height, share)
                .unwrap()
                .map(f64::to_degrees)
        };
        let near = |got: [f64; 2], want: [f64; 2]| {
            assert!(
                (0..2).all(|k| (got[k] - want[k]).abs() < 0.01),
                "{got:?}, not {want:?}"
            );
        };
        near(at([6.0, 6.0], 1.0, 1.0), [108.475, 108.475]);
        near(at([6.0, 6.0], 1.0, 0.5), [84.52, 84.52]);
        let square = 3.0 * std::f64::consts::SQRT_2 * (right / 4.0).det_tan();
        near(at([6.0, 6.0], square, 1.0), [90.0, 90.0]);
        near(at([3.0, 4.0], 0.0, 1.0), [126.87, 143.13]);
        assert!(toe_angles([0.0, 0.0], right, 1.0, 1.0).is_none());
    }

    /// 0.5 square off a floor, along a wall that leans 60, 90 or 120° from it: the way up it is
    /// 0.5 / sin(angle), and that times cos(angle / 2) is 0.5, 0.35355 and 0.28868.
    #[test]
    fn a_point_up_a_side_lies_nearer_the_chord_by_what_is_worked_out_by_hand() {
        for (degrees, want) in [(60.0_f64, 0.5), (90.0, 0.353553), (120.0, 0.288675)] {
            let (sin, cos) = degrees.to_radians().det_sin_cos();
            let wall = Vec3::new(sin, 0.0, -cos);
            let got = chord_nearer(wall, Vec3::new(0.0, 0.0, 1.0), 0.5 / sin);
            assert!((got - want).abs() < 1e-6, "{degrees}: {got}");
        }
    }
}
