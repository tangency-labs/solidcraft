//! Tests of the analytic surface datums ([`super`]). Each closed form comes from a construction
//! case (`crates/solidcore/tests/kernel_cases/construction/`), named beside its test.
//!
//! The refusing cases and the variant each one gives:
//! - `cov-axis-through-cylinder-refuses-a-flat-face`: `NoAxis` ([`a_flat_face_has_no_axis`]);
//! - `cov-point-center-refuses-a-flat-face`: `NoCentre` ([`a_flat_face_has_no_axis`]);
//! - `cov-axis-normal-to-a-cylinder-refuses-a-point-on-its-axis`: `PointOnAxis`
//!   ([`a_point_on_the_cylinder_axis_refuses`]);
//! - `cov-plane-tangent-refuses-a-point-on-the-axis`: `PointOnAxis`
//!   ([`a_point_on_the_cylinder_axis_refuses`]).

use super::*;
use crate::error::ErrorKind;
use crate::Kernel;
use std::f64::consts::{FRAC_1_SQRT_2, FRAC_PI_2, FRAC_PI_4};

const POINT_EPS: f64 = 1e-12;
const UNIT_EPS: f64 = 1e-15;

fn tol() -> Tolerances {
    Tolerances::of_model(&Kernel::default())
}

fn v(a: [f64; 3]) -> Vec3 {
    Vec3::from_array(a)
}

fn frame(origin: [f64; 3]) -> Frame {
    Frame {
        origin,
        x_axis: [1.0, 0.0, 0.0],
        y_axis: [0.0, 1.0, 0.0],
    }
}

fn assert_point(got: Point3, want: [f64; 3]) {
    let off = (got - v(want)).length();
    assert!(off <= POINT_EPS, "{got:?} is not {want:?} (off by {off})");
}

fn assert_unit(got: Vec3, want: [f64; 3]) {
    for (g, w) in got.to_array().into_iter().zip(want) {
        assert!((g - w).abs() <= UNIT_EPS, "{got:?} is not {want:?}");
    }
}

/// The datum refusal behind a result, or `None` when it succeeds.
fn refused<T>(r: Result<T>) -> Option<DatumFailure> {
    r.err().and_then(|e| e.datum_failure().copied())
}

#[test]
fn a_cylinder_label_reads_its_axis() {
    let s = Surface::Cylinder {
        frame: frame([60.0, 0.0, 0.0]),
        radius: 5.0,
    };
    let a = analytic_of(&s).unwrap();
    let line = axis_of(&a).unwrap();
    assert_point(line.origin, [60.0, 0.0, 0.0]);
    assert_unit(line.direction, [0.0, 0.0, 1.0]);
    assert_eq!(refused(centre_of(&a)), Some(DatumFailure::NoCentre));
}

#[test]
fn a_flat_face_has_no_axis() {
    let s = Surface::Plane {
        origin: [0.0, 0.0, 0.0],
        u_axis: [1.0, 0.0, 0.0],
        v_axis: [0.0, 1.0, 0.0],
    };
    let a = analytic_of(&s).unwrap();
    assert_eq!(refused(axis_of(&a)), Some(DatumFailure::NoAxis));
    assert_eq!(refused(centre_of(&a)), Some(DatumFailure::NoCentre));
}

#[test]
fn normalised_makes_directions_unit() {
    let a = Analytic::Cylinder {
        origin: v([0.0, 0.0, 0.0]),
        axis: v([0.0, 0.0, 3.0]),
        radius: 5.0,
    };
    let Analytic::Cylinder { axis, .. } = normalised(&a).unwrap() else {
        panic!("a cylinder normalises to a cylinder");
    };
    assert_unit(axis, [0.0, 0.0, 1.0]);

    let zero = Analytic::Cylinder {
        origin: v([0.0, 0.0, 0.0]),
        axis: v([0.0, 0.0, 0.0]),
        radius: 5.0,
    };
    assert_eq!(refused(normalised(&zero)), Some(DatumFailure::NoDirection));

    let negative = Analytic::Cylinder {
        origin: v([0.0, 0.0, 0.0]),
        axis: v([0.0, 0.0, 1.0]),
        radius: -1.0,
    };
    assert_eq!(
        normalised(&negative).err().map(|e| e.kind()),
        Some(ErrorKind::InvalidInput)
    );
}

#[test]
fn a_torus_label_reads_its_axis_and_centre() {
    let s = Surface::Torus {
        frame: frame([0.0, 60.0, 0.0]),
        major_radius: 10.0,
        minor_radius: 2.0,
        tube_start: 0.0,
    };
    let a = analytic_of(&s).unwrap();
    let line = axis_of(&a).unwrap();
    assert_point(line.origin, [0.0, 60.0, 0.0]);
    assert_unit(line.direction, [0.0, 0.0, 1.0]);
    assert_point(centre_of(&a).unwrap(), [0.0, 60.0, 0.0]);
}

#[test]
fn a_cone_label_reads_its_apex() {
    let s = Surface::Cone {
        frame: frame([0.0, 0.0, 0.0]),
        radius_at_origin: 2.0,
        half_angle: FRAC_PI_4,
    };
    let Analytic::Cone {
        apex,
        axis,
        half_angle,
    } = analytic_of(&s).unwrap()
    else {
        panic!("a cone label reads as a cone");
    };
    assert_point(apex, [0.0, 0.0, -2.0]);
    assert_unit(axis, [0.0, 0.0, 1.0]);
    assert!((half_angle - FRAC_PI_4).abs() <= POINT_EPS);

    let flipped = Surface::Cone {
        frame: frame([0.0, 0.0, 0.0]),
        radius_at_origin: 2.0,
        half_angle: -FRAC_PI_4,
    };
    let Analytic::Cone { apex, axis, .. } = analytic_of(&flipped).unwrap() else {
        panic!("a cone label reads as a cone");
    };
    assert_point(apex, [0.0, 0.0, 2.0]);
    assert_unit(axis, [0.0, 0.0, -1.0]);
}

#[test]
fn the_normal_line_of_a_cylinder_through_an_outside_point() {
    let a = analytic_of(&Surface::Cylinder {
        frame: frame([60.0, 0.0, 0.0]),
        radius: 5.0,
    })
    .unwrap();
    let (foot, n) = foot_and_normal(&a, v([66.0, 8.0, 5.0]), &tol()).unwrap();
    assert_point(foot, [63.0, 4.0, 5.0]);
    assert_unit(n, [0.6, 0.8, 0.0]);
    // The normal line through the foot holds the axis point at the same height.
    assert_point(foot - n * 5.0, [60.0, 0.0, 5.0]);
}

#[test]
fn a_point_on_the_cylinder_axis_refuses() {
    let a = Analytic::Cylinder {
        origin: v([60.0, 0.0, 0.0]),
        axis: v([0.0, 0.0, 1.0]),
        radius: 5.0,
    };
    assert_eq!(
        refused(foot_and_normal(&a, v([60.0, 0.0, 5.0]), &tol())),
        Some(DatumFailure::PointOnAxis)
    );
}

#[test]
fn the_tangent_plane_to_a_sphere() {
    let a = analytic_of(&Surface::Sphere {
        frame: frame([0.0, 0.0, 60.0]),
        radius: 5.0,
    })
    .unwrap();
    let (foot, n) = foot_and_normal(&a, v([0.0, 3.0, 64.0]), &tol()).unwrap();
    assert_point(foot, [0.0, 3.0, 64.0]);
    assert_unit(n, [0.0, 0.6, 0.8]);
    assert_eq!(
        refused(foot_and_normal(&a, v([0.0, 0.0, 60.0]), &tol())),
        Some(DatumFailure::PointOnAxis)
    );
}

#[test]
fn a_cone_foot() {
    let a = Analytic::Cone {
        apex: v([0.0, 0.0, 0.0]),
        axis: v([0.0, 0.0, 1.0]),
        half_angle: FRAC_PI_4,
    };
    let (foot, n) = foot_and_normal(&a, v([2.0, 0.0, 2.0]), &tol()).unwrap();
    assert_point(foot, [2.0, 0.0, 2.0]);
    assert_unit(n, [FRAC_1_SQRT_2, 0.0, -FRAC_1_SQRT_2]);
    assert_eq!(
        refused(foot_and_normal(&a, v([0.0, 0.0, -3.0]), &tol())),
        Some(DatumFailure::PointOnAxis)
    );
}

#[test]
fn a_torus_foot() {
    let a = Analytic::Torus {
        centre: v([0.0, 0.0, 0.0]),
        axis: v([0.0, 0.0, 1.0]),
        major: 10.0,
        minor: 2.0,
    };
    let (foot, n) = foot_and_normal(&a, v([15.0, 0.0, 0.0]), &tol()).unwrap();
    assert_point(foot, [12.0, 0.0, 0.0]);
    assert_unit(n, [1.0, 0.0, 0.0]);
    assert_eq!(
        refused(foot_and_normal(&a, v([10.0, 0.0, 0.0]), &tol())),
        Some(DatumFailure::PointOnAxis)
    );
}

#[test]
fn facing_on_a_cylinder() {
    let a = Analytic::Cylinder {
        origin: v([0.0, 0.0, 0.0]),
        axis: v([0.0, 0.0, 1.0]),
        radius: 5.0,
    };
    let at = v([5.0, 0.0, 3.0]);
    let p0 = facing_point(&a, at, v([0.0, 1.0, 0.0]), 0.0, &tol()).unwrap();
    assert_point(p0, [0.0, 5.0, 3.0]);
    let p90 = facing_point(&a, at, v([0.0, 1.0, 0.0]), FRAC_PI_2, &tol()).unwrap();
    assert_point(p90, [5.0, 0.0, 3.0]);
    assert_eq!(
        refused(facing_point(&a, at, v([0.0, 0.0, 1.0]), 0.0, &tol())),
        Some(DatumFailure::ReferenceAlongAxis)
    );
}

fn upright(x: f64, radius: f64) -> Analytic {
    Analytic::Cylinder {
        origin: v([x, 0.0, 0.0]),
        axis: v([0.0, 0.0, 1.0]),
        radius,
    }
}

#[test]
fn a_plane_touches_two_cylinders_on_the_picked_sides() {
    // Radii 5 and 3, 10 apart: a plane beside both leans (5 - 3) / 10, one between them
    // (5 + 3) / 10.
    let (a, b) = (upright(0.0, 5.0), upright(10.0, 3.0));
    let beside = 0.96f64.sqrt();
    for (at_a, at_b, normal) in [
        ([0.0, 5.0, 2.0], [10.0, 3.0, 9.0], [0.2, beside, 0.0]),
        ([0.0, -5.0, 2.0], [10.0, -3.0, 9.0], [0.2, -beside, 0.0]),
        ([0.0, 5.0, 2.0], [10.0, -3.0, 9.0], [0.8, 0.6, 0.0]),
        ([0.0, -5.0, 2.0], [10.0, 3.0, 9.0], [0.8, -0.6, 0.0]),
    ] {
        let ([p, q], sides) = shared_tangent(&a, v(at_a), &b, v(at_b), None, &tol()).unwrap();
        assert_point(p, [5.0 * normal[0], 5.0 * normal[1], 2.0]);
        // The plane there is 3 from the other axis too.
        let off = (v([10.0, 0.0, 0.0]) - p).dot(v(normal)).abs();
        assert!((off - 3.0).abs() < 1e-12, "{off}");
        // It touches that cylinder at the other pick's height.
        assert!(
            (q - p).dot(v(normal)).abs() < 1e-12 && (q.z - 9.0).abs() < 1e-12,
            "{q:?}"
        );
        assert!(
            (((q.x - 10.0) * (q.x - 10.0) + q.y * q.y).sqrt() - 3.0).abs() < 1e-12,
            "{q:?}"
        );
        // Its sides find it again when `b` has moved past the pick: the normal turns with the
        // line from axis to axis, here a quarter turn, to (0, 10).
        let moved = Analytic::Cylinder {
            origin: v([0.0, 10.0, 0.0]),
            axis: v([0.0, 0.0, 1.0]),
            radius: 3.0,
        };
        let ([p, _], again) =
            shared_tangent(&a, v(at_a), &moved, v(at_b), Some(sides), &tol()).unwrap();
        assert_eq!(again, sides);
        assert_point(p, [-5.0 * normal[1], 5.0 * normal[0], 2.0]);
    }
    // The other axis may point the other way.
    let down = Analytic::Cylinder {
        origin: v([10.0, 0.0, 4.0]),
        axis: v([0.0, 0.0, -1.0]),
        radius: 3.0,
    };
    let ([p, _], _) = shared_tangent(
        &a,
        v([0.0, 5.0, 2.0]),
        &down,
        v([10.0, 3.0, 9.0]),
        None,
        &tol(),
    )
    .unwrap();
    assert_point(p, [1.0, 5.0 * beside, 2.0]);
}

#[test]
fn two_cylinders_with_no_plane_between_them_are_refused() {
    let a = upright(0.0, 5.0);
    let (at_a, at_b) = (v([0.0, 5.0, 0.0]), v([1.0, 3.0, 0.0]));
    // One inside the other, and one round the same axis.
    for x in [1.0, 0.0] {
        assert_eq!(
            refused(shared_tangent(
                &a,
                at_a,
                &upright(x, 3.0),
                at_b,
                None,
                &tol()
            )),
            Some(DatumFailure::NoSharedTangent)
        );
    }
    let lying = Analytic::Cylinder {
        origin: v([20.0, 0.0, 0.0]),
        axis: v([0.0, 1.0, 0.0]),
        radius: 3.0,
    };
    assert_eq!(
        refused(shared_tangent(&a, at_a, &lying, at_b, None, &tol())),
        Some(DatumFailure::AxesNotParallel)
    );
    // Overlapping cylinders have no plane between them: picks on opposite sides take one beside.
    let near = upright(6.0, 3.0);
    let ([p, _], _) = shared_tangent(&a, at_a, &near, v([6.0, -3.0, 0.0]), None, &tol()).unwrap();
    assert!((p.x - 5.0 / 3.0).abs() < 1e-12, "{p:?}");
    // A plane between them that was asked for is refused, not swapped for one beside.
    assert_eq!(
        refused(shared_tangent(
            &a,
            at_a,
            &near,
            at_b,
            Some([true, true]),
            &tol()
        )),
        Some(DatumFailure::NoSharedTangent)
    );
}

#[test]
fn facing_on_a_sphere() {
    let a = Analytic::Sphere {
        centre: v([0.0, 0.0, 0.0]),
        radius: 5.0,
    };
    let at = v([0.0, 0.0, 1.0]);
    let p = facing_point(&a, at, v([0.0, 0.0, 2.0]), 0.0, &tol()).unwrap();
    assert_point(p, [0.0, 0.0, 5.0]);
    assert_eq!(
        refused(facing_point(&a, at, v([0.0, 0.0, 2.0]), 0.1, &tol())),
        Some(DatumFailure::NoAxis)
    );
}

#[test]
fn facing_on_a_cone_is_at_the_radius_of_its_height() {
    // Apex at the origin, axis z, half-angle 45 degrees: the radius at height 10 is 10.
    let a = Analytic::Cone {
        apex: v([0.0, 0.0, 0.0]),
        axis: v([0.0, 0.0, 1.0]),
        half_angle: FRAC_PI_4,
    };
    let at = v([5.0, 0.0, 10.0]);
    let p = facing_point(&a, at, v([1.0, 0.0, 0.0]), 0.0, &tol()).unwrap();
    assert_point(p, [10.0, 0.0, 10.0]);
    // Behind the apex there is no surface at that height.
    let behind = v([5.0, 0.0, -10.0]);
    assert_eq!(
        refused(facing_point(&a, behind, v([1.0, 0.0, 0.0]), 0.0, &tol())),
        Some(DatumFailure::BehindApex)
    );
}

#[test]
fn facing_on_a_torus_is_on_its_outer_equator_on_the_side_of_at() {
    let a = Analytic::Torus {
        centre: v([0.0, 0.0, 0.0]),
        axis: v([0.0, 0.0, 1.0]),
        major: 10.0,
        minor: 2.0,
    };
    let towards = v([1.0, 0.0, 0.0]);
    let east = facing_point(&a, v([5.0, 1.0, 3.0]), towards, 0.0, &tol()).unwrap();
    assert_point(east, [12.0, 0.0, 0.0]);
    let west = facing_point(&a, v([-5.0, 1.0, 3.0]), towards, 0.0, &tol()).unwrap();
    assert_point(west, [-12.0, 0.0, 0.0]);
}

#[test]
fn a_cone_point_off_the_axis_behind_the_apex_has_no_foot() {
    let a = Analytic::Cone {
        apex: v([0.0, 0.0, 0.0]),
        axis: v([0.0, 0.0, 1.0]),
        half_angle: FRAC_PI_4,
    };
    assert_eq!(
        refused(foot_and_normal(&a, v([2.0, 0.0, -5.0]), &tol())),
        Some(DatumFailure::BehindApex)
    );
}
