//! The loft that follows a centerline, through ops (`sweep::centerline`), against closed forms.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::float_arithmetic
)]

use std::f64::consts::{FRAC_PI_2, PI};

use solidcore_ops::sweep::centerline::{loft_centerline, straightened_planes};
use solidcore_ops::sweep::controlled::Piece;
use solidcore_ops::sweep::railed::RailSection;
use solidcore_ops::sweep::Curve;
use solidcore_ops::Error;
use solidcore_record::{Plane, Vec3};

const R: f64 = 10.0;

/// The quarter circle of radius [`R`] about the z axis from `(R, 0, 0)` to `(0, R, 0)`.
fn quarter() -> Vec<Piece> {
    vec![Piece::Arc {
        centre: [0.0; 3],
        axis: [0.0, 0.0, 1.0],
        start: [R, 0.0, 0.0],
        angle: FRAC_PI_2,
    }]
}

fn wire(corners: [[f64; 3]; 4]) -> Vec<Curve> {
    (0..4)
        .map(|i| Curve::Line {
            start: corners[i],
            end: corners[(i + 1) % 4],
        })
        .collect()
}

/// The square of side `2 h` about the quarter circle's start, in the plane y = 0 square to it.
fn first(h: f64) -> RailSection {
    RailSection {
        origin: [R, 0.0, 0.0],
        normal: [0.0, 1.0, 0.0],
        curves: wire([
            [R + h, 0.0, -h],
            [R + h, 0.0, h],
            [R - h, 0.0, h],
            [R - h, 0.0, -h],
        ]),
    }
}

/// The square of side `2 h` about the quarter circle's end, in the plane x = 0 square to it:
/// [`first`] turned a quarter turn about z.
fn last(h: f64) -> RailSection {
    RailSection {
        origin: [0.0, R, 0.0],
        normal: [-1.0, 0.0, 0.0],
        curves: wire([
            [0.0, R + h, -h],
            [0.0, R + h, h],
            [0.0, R - h, h],
            [0.0, R - h, -h],
        ]),
    }
}

/// Squares of side 2 and 4 at the ends of a quarter circle, each square to it: every station
/// is a square about the circle, square to it, its side growing evenly, so by Pappus the
/// volume is `R (pi / 2) (2^2 + 2 * 4 + 4^2) / 3`. The cubic skin through stations one degree
/// apart is asked within `h^2 / 6` of it, the share a skin straight between the stations would
/// lose (`h = pi / 180`).
#[test]
fn squares_lofted_along_a_quarter_circle_have_the_pappus_volume() {
    let body = loft_centerline(&[first(1.0), last(2.0)], &quarter(), true, false).unwrap();
    let v = body.volume(1e-10).unwrap();
    let want = R * FRAC_PI_2 * 28.0 / 3.0;
    let h = PI / 180.0;
    assert!((v - want).abs() <= h * h / 6.0 * want, "{v} against {want}");
}

/// The same sections given from the far end build the same solid.
#[test]
fn the_sections_may_run_against_the_centerline() {
    let body = loft_centerline(&[last(2.0), first(1.0)], &quarter(), true, false).unwrap();
    let v = body.volume(1e-10).unwrap();
    let want = R * FRAC_PI_2 * 28.0 / 3.0;
    let h = PI / 180.0;
    assert!((v - want).abs() <= h * h / 6.0 * want, "{v} against {want}");
}

/// Pulled straight, the end plane lies the arc's length along the start tangent +y, turned
/// back a quarter turn about z.
#[test]
fn the_end_plane_straightens_onto_the_start_tangent() {
    let v = Vec3::new;
    let planes = [
        Plane {
            origin: v(R, 0.0, 0.0),
            x: v(1.0, 0.0, 0.0),
            y: v(0.0, 0.0, 1.0),
        },
        Plane {
            origin: v(0.0, R, 0.0),
            x: v(0.0, 1.0, 0.0),
            y: v(0.0, 0.0, 1.0),
        },
    ];
    let middles = [[R, 0.0, 0.0], [0.0, R, 0.0]];
    let moved = straightened_planes(&quarter(), &planes, &middles).unwrap();
    let near = |a: Vec3, b: [f64; 3]| {
        [a.x - b[0], a.y - b[1], a.z - b[2]]
            .iter()
            .all(|d| d.abs() <= 1e-11)
    };
    assert!(near(moved[0].origin, [R, 0.0, 0.0]), "{:?}", moved[0]);
    assert!(
        near(moved[1].origin, [R, FRAC_PI_2 * R, 0.0]),
        "{:?}",
        moved[1]
    );
    assert!(near(moved[1].x, [1.0, 0.0, 0.0]) && near(moved[1].y, [0.0, 0.0, 1.0]));
}

/// The kernel's refusals reach ops in its words: a centerline that stops short of a section's
/// plane, and one with a corner. No centerline at all is an argument refused.
#[test]
fn a_centerline_that_cannot_carry_the_sections_is_refused() {
    let short = [Piece::Arc {
        centre: [0.0; 3],
        axis: [0.0, 0.0, 1.0],
        start: [R, 0.0, 0.0],
        angle: 1.0,
    }];
    match loft_centerline(&[first(1.0), last(2.0)], &short, true, false) {
        Err(Error::Refused { reason, .. }) => {
            assert!(
                reason.contains("does not reach a section's plane"),
                "{reason}"
            );
        }
        other => panic!("{other:?}"),
    }
    let cornered = [
        Piece::Line {
            a: [R, 0.0, 0.0],
            b: [R, R, 0.0],
        },
        Piece::Line {
            a: [R, R, 0.0],
            b: [0.0, R, 0.0],
        },
    ];
    match loft_centerline(&[first(1.0), last(2.0)], &cornered, true, false) {
        Err(Error::Unsupported(reason)) => {
            assert!(reason.contains("a centerline with a corner"), "{reason}");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(
        loft_centerline(&[first(1.0), last(2.0)], &[], true, false).err(),
        Some(Error::Argument)
    );
}
