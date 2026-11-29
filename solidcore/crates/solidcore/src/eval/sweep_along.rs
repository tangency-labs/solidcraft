//! How surfaces given by value stand to a sweep along a direction (an extrusion): whether the
//! sweep runs along a surface everywhere, so it never meets it, and whether flat faces meet at
//! an angle, so that each of them could end the sweep.
//!
//! Not upstream: the tests SolidCraft made on its own copies of the planes' normals and the
//! cylinders' axes when it chose the face an extrusion To an edge ends on, moved into the kernel
//! so that the application computes no geometry (docs/layers.md §1). The tolerance is theirs:
//! [`ANGLE_TOLERANCE`], on the sine of the angle between unit directions.

use super::geometry::{Frame, Surface};
use super::vec::{v3, VecExt};
use crate::math::Vec3;

/// Two unit directions are square (or parallel) when the cosine (or the sine) of the angle
/// between them is below this.
pub const ANGLE_TOLERANCE: f64 = 1e-6;

/// The unit normal of a plane given by value; `None` for any other surface or a plane whose
/// axes are parallel or not finite.
fn plane_normal(surface: &Surface) -> Option<Vec3> {
    match surface {
        Surface::Plane { u_axis, v_axis, .. } => v3(*u_axis).cross(v3(*v_axis)).normalized(),
        Surface::PlaneThrough {
            origin,
            u_point,
            v_point,
        } => {
            let o = v3(*origin);
            (v3(*u_point) - o).cross(v3(*v_point) - o).normalized()
        }
        _ => None,
    }
}

/// The unit axis of a frame: its x axis crossed with its y.
fn frame_axis(frame: &Frame) -> Option<Vec3> {
    v3(frame.x_axis).cross(v3(frame.y_axis)).normalized()
}

/// Whether a sweep along `direction` runs along `surface` everywhere: a plane whose normal is
/// square to `direction`, or a cylinder whose axis is parallel to it (the side of a prism or of
/// a cylinder along the sweep). Any other surface, or a plane or cylinder whose axes have no
/// direction, is not one the sweep runs along. `None` for a direction of no length or not
/// finite.
#[must_use]
pub fn runs_along(surface: &Surface, direction: [f64; 3]) -> Option<bool> {
    let d = v3(direction).normalized()?;
    Some(match surface {
        Surface::Plane { .. } | Surface::PlaneThrough { .. } => {
            plane_normal(surface).is_some_and(|n| n.dot(d).abs() < ANGLE_TOLERANCE)
        }
        Surface::Cylinder { frame, .. } => {
            frame_axis(frame).is_some_and(|a| a.cross(d).len() < ANGLE_TOLERANCE)
        }
        _ => false,
    })
}

/// Whether `surfaces` are planes of which at least two meet at an angle (their normals are not
/// parallel either way round): a ridge or a valley between flat faces. `None` when one of them
/// is not a plane or has no normal, so the question has no answer; `Some(false)` for planes
/// that are all parallel, and for fewer than two.
#[must_use]
pub fn planes_meet_at_angle(surfaces: &[Surface]) -> Option<bool> {
    let normals = surfaces
        .iter()
        .map(plane_normal)
        .collect::<Option<Vec<Vec3>>>()?;
    Some(normals.iter().enumerate().any(|(i, a)| {
        normals
            .iter()
            .skip(i + 1)
            .any(|c| a.cross(*c).len() > ANGLE_TOLERANCE)
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plane(u: [f64; 3], v: [f64; 3]) -> Surface {
        Surface::Plane {
            origin: [1.0, 2.0, 3.0],
            u_axis: u,
            v_axis: v,
        }
    }

    fn cylinder(x: [f64; 3], y: [f64; 3]) -> Surface {
        Surface::Cylinder {
            frame: Frame {
                origin: [0.0; 3],
                x_axis: x,
                y_axis: y,
            },
            radius: 2.0,
        }
    }

    /// A plane holding the direction and a cylinder about it are run along; a plane square to
    /// it, a slanted plane and a cylinder across it are not; a sphere never is; a direction of
    /// no length has no answer.
    #[test]
    fn a_sweep_runs_along_planes_holding_it_and_cylinders_about_it() {
        let z = [0.0, 0.0, 2.5];
        assert_eq!(
            runs_along(&plane([1.0, 0.0, 0.0], [0.0, 0.0, 1.0]), z),
            Some(true)
        );
        assert_eq!(
            runs_along(&plane([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]), z),
            Some(false)
        );
        assert_eq!(
            runs_along(&plane([1.0, 0.0, 1.0], [0.0, 1.0, 0.0]), z),
            Some(false)
        );
        let through = Surface::PlaneThrough {
            origin: [0.0; 3],
            u_point: [0.0, 3.0, 0.0],
            v_point: [0.0, 0.0, 4.0],
        };
        assert_eq!(runs_along(&through, z), Some(true));
        assert_eq!(
            runs_along(&cylinder([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]), z),
            Some(true)
        );
        assert_eq!(
            runs_along(&cylinder([1.0, 0.0, 0.0], [0.0, 0.0, 1.0]), z),
            Some(false)
        );
        let sphere = Surface::Sphere {
            frame: Frame {
                origin: [0.0; 3],
                x_axis: [1.0, 0.0, 0.0],
                y_axis: [0.0, 1.0, 0.0],
            },
            radius: 1.0,
        };
        assert_eq!(runs_along(&sphere, z), Some(false));
        assert_eq!(
            runs_along(&plane([1.0, 0.0, 0.0], [0.0, 0.0, 1.0]), [0.0; 3]),
            None
        );
        assert_eq!(
            runs_along(
                &plane([1.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
                [f64::NAN, 0.0, 1.0]
            ),
            None
        );
        // a plane whose axes are parallel has no normal: not run along
        assert_eq!(
            runs_along(&plane([1.0, 0.0, 0.0], [2.0, 0.0, 0.0]), z),
            Some(false)
        );
    }

    /// The tolerance is on the angle: a plane tilted by a tenth of it from the direction is run
    /// along, one tilted by ten times it is not.
    #[test]
    fn the_angle_tolerance_decides_a_nearly_held_direction() {
        let wall = plane([1.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
        assert_eq!(
            runs_along(&wall, [0.0, 0.1 * ANGLE_TOLERANCE, 1.0]),
            Some(true)
        );
        assert_eq!(
            runs_along(&wall, [0.0, 10.0 * ANGLE_TOLERANCE, 1.0]),
            Some(false)
        );
    }

    /// Two slopes of a roof meet at an angle; a plane and its reverse do not; a cylinder among
    /// them gives no answer.
    #[test]
    fn planes_at_a_ridge_meet_at_an_angle_parallel_ones_do_not() {
        let left = plane([0.0, 1.0, 0.0], [1.0, 0.0, 1.0]);
        let right = plane([0.0, 1.0, 0.0], [1.0, 0.0, -1.0]);
        assert_eq!(
            planes_meet_at_angle(&[left.clone(), right.clone()]),
            Some(true)
        );
        let up = plane([1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let down = plane([0.0, 1.0, 0.0], [1.0, 0.0, 0.0]);
        assert_eq!(planes_meet_at_angle(&[up.clone(), down]), Some(false));
        assert_eq!(planes_meet_at_angle(std::slice::from_ref(&up)), Some(false));
        assert_eq!(
            planes_meet_at_angle(&[left, cylinder([1.0, 0.0, 0.0], [0.0, 1.0, 0.0])]),
            None
        );
    }
}
