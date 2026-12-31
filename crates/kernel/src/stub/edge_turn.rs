//! The stub build's direction and frame measures, under the solidcore build's names: the angle
//! between two directions, a point's distance from a line, a cone's radius, how far two stretches
//! of one line overlap, how far a frame or a pose moved, and the turn that makes a side parallel
//! to a line. solidcore's maths answers them; the stub has none, so each is unanswered with a value
//! no caller takes for an answer (NaN), and the turn is refused as no line.
// The stub answers without reading the arguments.
#![allow(unused_variables)]

use solidcraft_kernel_api::measure::ParallelTurnError;

use super::unanswered;

/// The angle in degrees between two directions: unanswered (NaN).
#[must_use]
pub fn angle_between_deg(a: [f64; 3], b: [f64; 3]) -> f64 {
    unanswered("angle_between_deg", f64::NAN)
}

/// How far two stretches of one line overlap: unanswered (NaN).
#[must_use]
pub fn coaxial_overlap(a: ([f64; 3], [f64; 3], (f64, f64)), b: ([f64; 3], [f64; 3], (f64, f64)), dist_tol: f64, turn_tol: f64) -> f64 {
    unanswered("coaxial_overlap", f64::NAN)
}

/// The radius of a cone at `from_apex` along its axis: unanswered (NaN).
#[must_use]
pub fn cone_radius(from_apex: f64, half_angle: f64) -> f64 {
    unanswered("cone_radius", f64::NAN)
}

/// How far point `p` lies from a line: unanswered (NaN).
#[must_use]
pub fn distance_to_line(origin: [f64; 3], dir: [f64; 3], p: [f64; 3]) -> f64 {
    unanswered("distance_to_line", f64::NAN)
}

/// How far a frame's origin and Z axis moved: unanswered (NaN, NaN).
#[must_use]
pub fn frame_z_deviation(before: &[[f64; 4]; 4], after: &[[f64; 4]; 4]) -> (f64, f64) {
    unanswered("frame_z_deviation", (f64::NAN, f64::NAN))
}

/// How far two rigid transforms differ: unanswered (NaN, NaN).
#[must_use]
pub fn rigid_pose_delta(a: &[[f64; 4]; 4], b: &[[f64; 4]; 4]) -> (f64, f64) {
    unanswered("rigid_pose_delta", (f64::NAN, f64::NAN))
}

/// The turn about `axis` that makes a side parallel to `line`: refused as no line, as the stub
/// reads no direction.
///
/// # Errors
/// Always, in the stub build: [`ParallelTurnError::NotALine`].
pub fn turn_to_parallel(axis: [f64; 3], face_normal: [f64; 3], line: [f64; 3]) -> Result<f64, ParallelTurnError> {
    unanswered("turn_to_parallel", Err(ParallelTurnError::NotALine))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_stub_answers_no_direction_measure() {
        let (x, z) = ([1.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
        assert!(angle_between_deg(x, z).is_nan() && distance_to_line([0.0; 3], x, z).is_nan() && cone_radius(1.0, 0.5).is_nan());
        assert!(coaxial_overlap(([0.0; 3], x, (0.0, 1.0)), ([0.0; 3], x, (0.0, 1.0)), 1e-6, 1e-6).is_nan());
        let id = [[1.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 0.0, 1.0]];
        assert!(frame_z_deviation(&id, &id).0.is_nan() && rigid_pose_delta(&id, &id).1.is_nan());
        assert_eq!(turn_to_parallel(z, x, [0.0, 1.0, 0.0]), Err(ParallelTurnError::NotALine));
    }
}
