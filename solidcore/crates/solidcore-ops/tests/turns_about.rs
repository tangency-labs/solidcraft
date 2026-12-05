//! Whether a record surface is one of revolution about a given line (`axial_section::turns_about`):
//! the z of a cylinder's, cone's, sphere's or torus's frame, or a placed revolution's axis mapped
//! by its matrix, the axis its seam is a profile about, compared with the line within the
//! model's tolerance (#4704).
#![allow(clippy::unwrap_used)]

use solidcore_ops::axial_section::turns_about;
use solidcore_record::brep::{Curve, Frame, Surface};

/// A frame at `origin` with axes `x_axis` and `y_axis` (its z is their cross product).
fn frame(origin: [f64; 3], x_axis: [f64; 3], y_axis: [f64; 3]) -> Frame {
    Frame {
        origin,
        x_axis,
        y_axis,
    }
}

#[test]
fn a_cylinder_turns_about_its_frame_z_wherever_the_line_starts_and_whichever_way_it_points() {
    let cylinder = Surface::Cylinder {
        frame: frame([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        radius: 3.0,
    };
    assert!(turns_about(
        &cylinder,
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
        1e-6,
        50.0
    ));
    assert!(turns_about(
        &cylinder,
        [0.0, 0.0, -7.0],
        [0.0, 0.0, -2.0],
        1e-6,
        50.0
    ));
}

#[test]
fn a_surface_does_not_turn_about_a_line_moved_or_tilted_off_its_axis() {
    let cone = Surface::Cone {
        frame: frame([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        radius_at_origin: 2.0,
        half_angle: 0.3,
    };
    // Moved along x by 10 mm: the body offset of #4704's review.
    assert!(!turns_about(
        &cone,
        [10.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
        1e-6,
        50.0
    ));
    // Through the cone's origin but along another line of the plane.
    assert!(!turns_about(
        &cone,
        [0.0, 0.0, 0.0],
        [0.0, 1.0, 1.0],
        1e-6,
        50.0
    ));
}

#[test]
fn a_sphere_turns_only_about_its_frame_z_not_about_every_line_through_its_centre() {
    let sphere = Surface::Sphere {
        frame: frame([1.0, 2.0, 3.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]),
        radius: 12.5,
    };
    assert!(turns_about(
        &sphere,
        [5.0, 2.0, 3.0],
        [1.0, 0.0, 0.0],
        1e-6,
        25.0
    ));
    assert!(!turns_about(
        &sphere,
        [1.0, 2.0, 3.0],
        [0.0, 0.0, 1.0],
        1e-6,
        25.0
    ));
}

#[test]
fn a_plane_or_an_axis_of_no_length_turns_about_nothing() {
    let plane = Surface::Plane {
        origin: [0.0, 0.0, 0.0],
        u_axis: [1.0, 0.0, 0.0],
        v_axis: [0.0, 1.0, 0.0],
    };
    assert!(!turns_about(
        &plane,
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
        1e-6,
        50.0
    ));
    let torus = Surface::Torus {
        frame: frame([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        major_radius: 5.0,
        minor_radius: 1.0,
        tube_start: 0.0,
    };
    assert!(!turns_about(
        &torus,
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 0.0],
        1e-6,
        50.0
    ));
    assert!(turns_about(
        &torus,
        [0.0, 0.0, 4.0],
        [0.0, 0.0, 1.0],
        1e-6,
        50.0
    ));
}

#[test]
fn a_placed_revolution_turns_about_its_axis_mapped_by_its_matrix() {
    // A line turned about z through the origin, then turned a quarter about x (z goes to -y)
    // and moved 5 along x: it turns about the line through (5, 0, 0) along y.
    let revolution = Surface::PlacedRevolution {
        profile: Box::new(Curve::Line {
            start: [2.0, 0.0, 0.0],
            end: [2.0, 0.0, 10.0],
        }),
        origin: [0.0, 0.0, 0.0],
        axis: [0.0, 0.0, 1.0],
        matrix: [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, -1.0, 0.0, 0.0],
            [5.0, 0.0, 0.0, 1.0],
        ],
        forward: true,
    };
    assert!(turns_about(
        &revolution,
        [5.0, 3.0, 0.0],
        [0.0, 1.0, 0.0],
        1e-6,
        50.0
    ));
    assert!(!turns_about(
        &revolution,
        [0.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
        1e-6,
        50.0
    ));
}
