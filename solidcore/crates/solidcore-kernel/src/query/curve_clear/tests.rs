use super::*;
use crate::curve::from_parameters::from_parameters as curve_of;
use crate::eval::Curve as CurveRecord;
use crate::kernel::KernelOptions;
use std::f64::consts::{PI, TAU};

const GAP: f64 = 1e-5;

fn world() -> Frame {
    Frame {
        origin: [0.0; 3],
        x_axis: [1.0, 0.0, 0.0],
        y_axis: [0.0, 1.0, 0.0],
    }
}

/// Whether `curve` over `interval` is proved clear of `surface` inside the cube of half side `half`.
fn clear(
    curve: &CurveRecord,
    interval: [f64; 2],
    surface: &Record,
    domain: [[f64; 2]; 2],
    half: f64,
) -> bool {
    let k = Kernel::new(&KernelOptions::default());
    let made = curve_of(&k, curve, interval).unwrap();
    let within = [Vec3::new(-half, -half, -half), Vec3::new(half, half, half)];
    let found = clear_of_surface(&k, &[made], surface, domain, &within, GAP).unwrap();
    found.expect("a form to bound by") == Clearance::Clear
}

fn line(start: [f64; 3], end: [f64; 3]) -> CurveRecord {
    CurveRecord::Line { start, end }
}

const TURN: [[f64; 2]; 2] = [[0.0, TAU], [-5.0, 5.0]];

/// Lines 1000 long square to the axis of a cylinder of radius 1, `h` from it: they cross it twice within
/// 2 sqrt(1 - h²) for `h` under 1, 0.0089 long at `h` = 0.99999, and miss it by `h` - 1 over it.
#[test]
fn a_line_that_dips_into_a_small_cylinder_is_seen() {
    let round = Record::Cylinder {
        frame: world(),
        radius: 1.0,
    };
    for (h, misses) in [
        (0.5, false),
        (0.999_99, false),
        (1.0, false),
        (1.001, true),
        (1.1, true),
    ] {
        // Off its middle, so that no halving meets the cylinder at a shared point.
        let l = line([-487.3, h, 0.0], [512.7, h, 0.0]);
        assert_eq!(
            clear(&l, [0.0, 1.0], &round, TURN, 600.0),
            misses,
            "{h} from the axis"
        );
    }
}

/// The cubic y = 3 a t (1 - t), z = 0, x = t: its top is 3 a / 4 at the middle, its two ends on y = 0. A
/// plane at y = 0.75 a (1 ± 1e-3) misses it or cuts it, whatever is read at its ends.
#[test]
fn a_bulge_between_the_ends_of_a_spline_is_seen() {
    let bulge = CurveRecord::Spline {
        knots: vec![0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0],
        points: vec![
            [0.0, 0.0, 0.0],
            [1.0 / 3.0, 4.0, 0.0],
            [2.0 / 3.0, 4.0, 0.0],
            [1.0, 0.0, 0.0],
        ],
    };
    for (y, misses) in [(3.003, true), (2.997, false)] {
        let level = Record::Plane {
            origin: [0.0, y, 0.0],
            u_axis: [1.0, 0.0, 0.0],
            v_axis: [0.0, 0.0, 1.0],
        };
        let got = clear(&bulge, [0.0, 1.0], &level, [[-1.0, 2.0], [-1.0, 1.0]], 10.0);
        assert_eq!(got, misses, "y = {y}");
    }
    // Over the first tenth it stays under y = 3 * 4 * 0.1 * 0.9 = 1.08.
    let level = Record::Plane {
        origin: [0.0, 1.081, 0.0],
        u_axis: [1.0, 0.0, 0.0],
        v_axis: [0.0, 0.0, 1.0],
    };
    let domain = [[-1.0, 2.0], [-1.0, 1.0]];
    assert!(clear(&bulge, [0.0, 0.1], &level, domain, 10.0));
    assert!(!clear(&bulge, [0.0, 0.101], &level, domain, 10.0));
}

/// The circle of radius 3 about the origin in z = 0 against a sphere, a cone and a torus: the sphere about
/// (5, 0, 0) of radius 2 touches it at (3, 0, 0); the cone of radius 2 + z / 2 is 1 cos(atan 1/2) away, and one
/// of 3 + z / 2 holds it; the torus of radii 5 and 1.9 is 0.1 away.
#[test]
fn a_circle_is_held_against_each_closed_form() {
    let circle = CurveRecord::Circle {
        frame: world(),
        radius: 3.0,
    };
    let at = |x: f64| Frame {
        origin: [x, 0.0, 0.0],
        ..world()
    };
    let half = det::atan2(0.5, 1.0);
    for (what, surface, misses) in [
        (
            "touching sphere",
            Record::Sphere {
                frame: at(5.0),
                radius: 2.0,
            },
            false,
        ),
        (
            "smaller sphere",
            Record::Sphere {
                frame: at(5.0),
                radius: 1.99,
            },
            true,
        ),
        (
            "cone beside it",
            Record::Cone {
                frame: world(),
                radius_at_origin: 2.0,
                half_angle: half,
            },
            true,
        ),
        (
            "cone through it",
            Record::Cone {
                frame: world(),
                radius_at_origin: 3.0,
                half_angle: half,
            },
            false,
        ),
        (
            "torus",
            Record::Torus {
                frame: world(),
                major_radius: 5.0,
                minor_radius: 1.9,
                tube_start: 0.0,
            },
            true,
        ),
        (
            "torus that crosses its axis",
            // Its tube reaches 4 past the axis, to a radius of 3 on the other side.
            Record::Torus {
                frame: world(),
                major_radius: 0.5,
                minor_radius: 3.5,
                tube_start: 0.0,
            },
            false,
        ),
    ] {
        assert_eq!(
            clear(&circle, [0.0, 2.0 * PI], &surface, TURN, 10.0),
            misses,
            "{what}"
        );
    }
}

/// The saddle z = x y over the square of side 2, one bilinear patch: at (0.5, 0.5) it is at 0.25. A line
/// straight down through there ends 0.01 above it or 0.01 below; one that ends outside the box asked
/// about isn't looked at.
#[test]
fn a_line_is_held_against_a_spline_net() {
    let saddle = Record::Spline {
        u_knots: vec![-1.0, -1.0, 1.0, 1.0],
        v_knots: vec![-1.0, -1.0, 1.0, 1.0],
        points: vec![
            vec![[-1.0, -1.0, 1.0], [-1.0, 1.0, -1.0]],
            vec![[1.0, -1.0, -1.0], [1.0, 1.0, 1.0]],
        ],
    };
    let domain = [[-1.0, 1.0], [-1.0, 1.0]];
    let down = |z: f64| line([0.5, 0.5, 2.0], [0.5, 0.5, z]);
    assert!(clear(&down(0.26), [0.0, 1.0], &saddle, domain, 10.0));
    assert!(!clear(&down(0.24), [0.0, 1.0], &saddle, domain, 10.0));
    assert!(clear(&down(0.24), [0.0, 1.0], &saddle, domain, 0.2));
}

#[test]
fn a_gap_of_nothing_is_refused() {
    let k = Kernel::new(&KernelOptions::default());
    let level = Record::Plane {
        origin: [0.0; 3],
        u_axis: [1.0, 0.0, 0.0],
        v_axis: [0.0, 1.0, 0.0],
    };
    let box_ = [Vec3::new(-1.0, -1.0, -1.0), Vec3::new(1.0, 1.0, 1.0)];
    for gap in [0.0, -1.0, f64::NAN] {
        assert!(clear_of_surface(&k, &[], &level, TURN, &box_, gap).is_err());
    }
}
