//! Whether a record surface is one of revolution about a given line (`axial_section::turns_about`):
//! the z of a cylinder's, cone's, sphere's or torus's frame, or a placed revolution's axis mapped
//! by its matrix, the axis its seam is a profile about, compared with the line within the
//! model's tolerance (#4704).
#![allow(clippy::unwrap_used)]

use solidcore_ops::axial_section::{runs_down, turns_about};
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

/// The points of a curve at each eighth of a turn from 0 to `last`: `at(cos, sin, eighths)`.
fn eighths(last: usize, at: impl Fn(f64, f64, f64) -> [f64; 3]) -> Vec<[f64; 3]> {
    let d = std::f64::consts::FRAC_1_SQRT_2;
    let turn = [
        (1.0, 0.0),
        (d, d),
        (0.0, 1.0),
        (-d, d),
        (-1.0, 0.0),
        (-d, -d),
        (0.0, -1.0),
        (d, -d),
        (1.0, 0.0),
    ];
    turn.iter()
        .take(last + 1)
        .zip(0_u8..)
        .map(|(&(cos, sin), k)| at(cos, sin, f64::from(k)))
        .collect()
}

#[test]
fn a_cylinders_ruling_runs_down_it_and_its_rim_and_a_helix_do_not() {
    let cylinder = Surface::Cylinder {
        frame: frame([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        radius: 3.0,
    };
    let ruling = eighths(8, |_, _, k| [3.0, 0.0, k]);
    let rim = eighths(8, |cos, sin, _| [3.0 * cos, 3.0 * sin, 0.0]);
    let helix = eighths(8, |cos, sin, k| [3.0 * cos, 3.0 * sin, k]);
    // Its ends are in one plane through the axis, on opposite sides of it.
    let half_the_rim = eighths(4, |cos, sin, _| [3.0 * cos, 3.0 * sin, 0.0]);
    assert!(runs_down(&cylinder, &ruling, 1e-6));
    assert!(!runs_down(&cylinder, &rim, 1e-6));
    assert!(!runs_down(&cylinder, &helix, 1e-6));
    assert!(!runs_down(&cylinder, &half_the_rim, 1e-6));
}

#[test]
fn a_torus_section_runs_down_it_and_the_way_round_it_does_not() {
    let torus = Surface::Torus {
        frame: frame([0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        major_radius: 10.0,
        minor_radius: 2.0,
        tube_start: 0.0,
    };
    // The half circle over the tube at one angle about the axis: curved, in one half plane.
    let section = eighths(4, |cos, sin, _| [10.0 + 2.0 * cos, 0.0, 2.0 * sin]);
    // A quarter of the outer rim goes round the axis, as the long seam of a bent pipe does.
    let rim = eighths(2, |cos, sin, _| [12.0 * cos, 12.0 * sin, 0.0]);
    assert!(runs_down(&torus, &section, 1e-6));
    assert!(!runs_down(&torus, &rim, 1e-6));
}

#[test]
fn on_a_surface_that_is_not_turned_only_a_straight_line_runs_down() {
    let plane = Surface::Plane {
        origin: [0.0, 0.0, 0.0],
        u_axis: [1.0, 0.0, 0.0],
        v_axis: [0.0, 1.0, 0.0],
    };
    let line = eighths(8, |_, _, k| [4.0 * k, 3.0 * k, 0.0]);
    let parabola = eighths(8, |_, _, k| [4.0 * k, k * k, 0.0]);
    assert!(runs_down(&plane, &line, 1e-6));
    assert!(!runs_down(&plane, &parabola, 1e-6));
    assert!(!runs_down(&plane, &[], 1e-6));
    assert!(!runs_down(&plane, &[[1.0, 0.0, 0.0]], 1e-6));
}
