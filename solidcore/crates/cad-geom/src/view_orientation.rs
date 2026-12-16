//! A drawing view's line of sight and its turn in the paper plane, from the view's paper basis.
//! The basis is paper x and paper y; the view looks along `y × x`. Also the orbit angles of a
//! camera given by the point it looks from ([`eye_angles`]).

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

/// A horizontal sight shorter than this (in a unit direction) looks straight up or down: the
/// heading is then 0.
const VERTICAL_SIGHT: f64 = 1e-10;

/// The orbit angles of a camera that looks from an eye point at a target, about a Z-up world:
/// `yaw` turns the heading clockwise seen from above (0 looks along +Y), `pitch` lifts the eye
/// above the target's level, `distance` is from the eye to the target and `roll` turns the
/// screen anticlockwise from the level view's up.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EyeAngles {
    /// Radians clockwise seen from above; 0 looks along +Y.
    pub yaw: f64,
    /// Radians of the eye above the target's level, within ±π/2.
    pub pitch: f64,
    /// From the eye to the target.
    pub distance: f64,
    /// Radians anticlockwise from the level view's screen up, within ±π.
    pub roll: f64,
}

/// Why [`eye_angles`] gives no angles.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EyeRefusal {
    /// The eye is on the target, or the line between them is not finite: there is no direction.
    EyeOnTarget,
    /// The screen's up lies along the line of sight, so it gives no turn.
    UpAlongSight,
}

/// The orbit angles ([`EyeAngles`]) of a camera at `eye` looking at `target`, its screen's up
/// leaning toward the world direction `up` (`None`: the level view, roll 0). Looking straight
/// up or down the heading is 0. Pitch comes from `atan2`, not `asin`: near a pole `asin` of the
/// height loses the angle's last digits.
///
/// # Errors
/// [`EyeRefusal::EyeOnTarget`] when the eye is on the target, [`EyeRefusal::UpAlongSight`] when
/// `up` is zero or along the line from `eye` to `target`.
pub fn eye_angles(eye: Vec3, target: Vec3, up: Option<Vec3>) -> Result<EyeAngles, EyeRefusal> {
    let offset = eye - target;
    let distance = offset.len();
    let back = offset
        .normalized()
        .filter(|_| distance.is_finite())
        .ok_or(EyeRefusal::EyeOnTarget)?;
    let level = det::hypot(back.x, back.y);
    let vertical = level < VERTICAL_SIGHT;
    let yaw = if vertical {
        0.0
    } else {
        det::atan2(-back.x, -back.y)
    };
    let pitch = det::atan2(back.z, level);
    let roll = match up {
        None => 0.0,
        Some(up) => {
            // The level view's screen right is horizontal, a quarter turn clockwise from the
            // heading seen from above: (cos yaw, -sin yaw, 0).
            let right = if vertical {
                Vec3::X
            } else {
                Vec3::new(-back.y / level, back.x / level, 0.0)
            };
            let screen_up = back.cross(right).normalized().unwrap_or(Vec3::Z);
            let (across, along) = (up.dot(right), up.dot(screen_up));
            // Not greater, NaN included: no turn can be read from it.
            let turn = det::hypot(across, along);
            if turn.partial_cmp(&(1e-9 * up.len())) != Some(std::cmp::Ordering::Greater) {
                return Err(EyeRefusal::UpAlongSight);
            }
            det::atan2(-across, along)
        }
    };
    Ok(EyeAngles {
        yaw,
        pitch,
        distance,
        roll,
    })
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

    #[test]
    fn an_eye_gives_the_orbit_angles_of_its_view() {
        use super::{EyeRefusal, eye_angles};
        use std::f64::consts::{FRAC_PI_2, FRAC_PI_4};
        let near = |a: f64, b: f64| (a - b).abs() < 1e-12;
        // From the front (-Y) looking along +Y: heading 0, level.
        let a = eye_angles(Vec3::new(0.0, -10.0, 0.0), Vec3::ZERO, None).unwrap();
        assert!(near(a.yaw, 0.0) && near(a.pitch, 0.0) && near(a.distance, 10.0) && a.roll == 0.0);
        // From +X looking along -X: a quarter turn clockwise seen from above is -π/2.
        let a = eye_angles(Vec3::new(5.0, 0.0, 0.0), Vec3::ZERO, None).unwrap();
        assert!(near(a.yaw, -FRAC_PI_2) && near(a.pitch, 0.0));
        // Up and to the front: pitch 45°, distance along the diagonal.
        let a = eye_angles(Vec3::new(0.0, -3.0, 3.0), Vec3::ZERO, None).unwrap();
        assert!(near(a.pitch, FRAC_PI_4) && near(a.distance, 18f64.sqrt()));
        // Straight down: heading 0, pitch π/2; +Y up on screen is no turn, +X up is a quarter turn.
        let top = Vec3::new(0.0, 0.0, 7.0);
        let a = eye_angles(top, Vec3::ZERO, Some(Vec3::Y)).unwrap();
        assert!(near(a.yaw, 0.0) && near(a.pitch, FRAC_PI_2) && near(a.roll, 0.0));
        let a = eye_angles(top, Vec3::ZERO, Some(Vec3::X)).unwrap();
        assert!(near(a.roll.abs(), FRAC_PI_2));
        // World +Z up on a level view is roll 0; leaning it toward the screen's right turns it.
        let a = eye_angles(Vec3::new(0.0, -10.0, 0.0), Vec3::ZERO, Some(Vec3::Z)).unwrap();
        assert!(near(a.roll, 0.0));
        let a = eye_angles(
            Vec3::new(0.0, -10.0, 0.0),
            Vec3::ZERO,
            Some(Vec3::new(1.0, 0.0, 1.0)),
        )
        .unwrap();
        assert!(near(a.roll, -FRAC_PI_4));
        assert_eq!(
            eye_angles(Vec3::new(1.0, 2.0, 3.0), Vec3::new(1.0, 2.0, 3.0), None),
            Err(EyeRefusal::EyeOnTarget)
        );
        assert_eq!(
            eye_angles(Vec3::new(f64::INFINITY, 0.0, 0.0), Vec3::ZERO, None),
            Err(EyeRefusal::EyeOnTarget)
        );
        assert_eq!(
            eye_angles(top, Vec3::ZERO, Some(Vec3::Z)),
            Err(EyeRefusal::UpAlongSight)
        );
        assert_eq!(
            eye_angles(top, Vec3::ZERO, Some(Vec3::ZERO)),
            Err(EyeRefusal::UpAlongSight)
        );
    }
}
