//! The 3D view's light seen from below a model: a view below level lights the model as the mirror
//! image of it seen from above, across the level plane square to the world's up, so an underside
//! seen from below is lit as a top seen from above. The light turns over smoothly in a band just
//! below level, so orbiting through it never changes a face's brightness in a step.

use cad_values::Vec3;

use crate::vec_geom::Vec3Geom;

/// How far a view looking back along `view_dir` (from the model toward the eye, a unit vector)
/// has turned the light over about the world's `up` (a unit vector): 1 from above or level with
/// the model, lit as always; -1 from further below than `band`, the sine of the view's angle below
/// level; smoothly (a smoothstep) in between.
#[must_use]
pub fn light_turn(view_dir: Vec3, up: Vec3, band: f64) -> f64 {
    let t = if band > 0.0 {
        (-view_dir.dot(up) / band).clamp(0.0, 1.0)
    } else {
        0.0
    };
    1.0 - 2.0 * t * t * (3.0 - 2.0 * t)
}

/// `v` with its part along `up` (a unit vector) scaled by `turn`: as it is at 1, mirrored across
/// the plane square to `up` at -1.
#[must_use]
pub fn turned_over(v: Vec3, up: Vec3, turn: f64) -> Vec3 {
    v - up * (v.dot(up) * (1.0 - turn))
}

#[cfg(test)]
mod tests {
    use cad_values::Vec3;

    use super::{light_turn, turned_over};

    #[test]
    fn the_light_turns_over_smoothly_below_level_and_not_above() {
        let level = Vec3::new(0.0, -1.0, 0.0);
        assert_eq!(light_turn(Vec3::Z, Vec3::Z, 0.25), 1.0);
        assert_eq!(light_turn(level, Vec3::Z, 0.25), 1.0);
        assert_eq!(light_turn(Vec3::new(0.0, 0.0, -1.0), Vec3::Z, 0.25), -1.0);
        let half = Vec3::new(0.0, -(1.0f64 - 0.125 * 0.125).sqrt(), -0.125);
        assert!(light_turn(half, Vec3::Z, 0.25).abs() < 1e-12);
        let v = Vec3::new(-0.3, 0.2, 0.6);
        assert_eq!(turned_over(v, Vec3::Z, 1.0), v);
        assert_eq!(turned_over(v, Vec3::Z, -1.0), Vec3::new(-0.3, 0.2, -0.6));
        assert_eq!(turned_over(v, Vec3::Y, -1.0), Vec3::new(-0.3, -0.2, 0.6));
    }
}
