//! How far a profile revolves before a plane stops it, and whether an end cap lies in that plane.
//!
//! The sketch is XZ: origin at the world origin, sketch X along world +X, sketch Y along world
//! −Z, so the sketch normal is +Y. The axis origin is the sketch origin and the axis direction
//! `[0, −1]` is world +Z. Positive rotation about +Z carries +X toward +Y. The profile is the
//! square `(2, 0)–(4, 0)–(4, 2)–(2, 2)` in sketch coordinates, radii 2 and 4.

use std::f64::consts::{FRAC_PI_2, FRAC_PI_6, PI};

use solidcore::geom::revolve_plane::{
    Extremum, Frame, ProfileSeg, StopPlane, SweepToPlane, sweep_end_cap_faces, sweep_to_plane,
};

const CLOSE: f64 = 1e-12;

fn frame() -> Frame {
    Frame {
        origin: [0.0, 0.0, 0.0],
        axis_x: [1.0, 0.0, 0.0],
        axis_y: [0.0, 0.0, -1.0],
    }
}

fn square() -> [ProfileSeg; 4] {
    [
        ProfileSeg::Line {
            a: [2.0, 0.0],
            b: [4.0, 0.0],
        },
        ProfileSeg::Line {
            a: [4.0, 0.0],
            b: [4.0, 2.0],
        },
        ProfileSeg::Line {
            a: [4.0, 2.0],
            b: [2.0, 2.0],
        },
        ProfileSeg::Line {
            a: [2.0, 2.0],
            b: [2.0, 0.0],
        },
    ]
}

/// The same square with every sketch x set to 0: the loop collapses onto the axis.
fn square_on_axis() -> [ProfileSeg; 4] {
    [
        ProfileSeg::Line {
            a: [0.0, 0.0],
            b: [0.0, 0.0],
        },
        ProfileSeg::Line {
            a: [0.0, 0.0],
            b: [0.0, 2.0],
        },
        ProfileSeg::Line {
            a: [0.0, 2.0],
            b: [0.0, 2.0],
        },
        ProfileSeg::Line {
            a: [0.0, 2.0],
            b: [0.0, 0.0],
        },
    ]
}

fn ask(axis_dir: [f64; 2], segments: &[ProfileSeg], target: StopPlane) -> SweepToPlane {
    sweep_to_plane(frame(), [0.0, 0.0], axis_dir, segments, target)
}

fn axis() -> [f64; 2] {
    [0.0, -1.0]
}

/// YZ, normal +X, contains the axis. From +X, both directions meet x = 0 after a quarter turn,
/// so both sweep angles are π/2.
#[test]
fn a_right_angle_plane_through_the_axis_is_two_quarter_turns() {
    let got = ask(
        axis(),
        &square(),
        StopPlane {
            origin: [0.0, 0.0, 0.0],
            normal: [1.0, 0.0, 0.0],
        },
    );
    assert!(
        matches!(got, SweepToPlane::ThroughAxis { attempts: [(a, _), (b, _)], .. }
            if (a - FRAC_PI_2).abs() < CLOSE && (b - FRAC_PI_2).abs() < CLOSE),
        "both ways to YZ are a quarter turn"
    );
}

/// Normal `[−1/2, √3/2, 0]` is the plane through Z at 30° from +X toward +Y: its trace is
/// `y = x / √3`, because `n · (cos θ, sin θ) = sin(θ − π/6)`. Positive rotation meets it at π/6.
/// The positive-rotation tangent there, `(−sin θ, cos θ)`, equals the plane normal, so that end
/// cap faces +normal. The plane's other ray is at `π/6 + π`. The other way reaches it in `5π/6`,
/// and the positive-rotation tangent on that ray is −normal, so that end cap does not.
#[test]
fn a_plane_thirty_degrees_toward_positive_y_is_through_the_axis() {
    let normal = [-0.5, 3f64.sqrt() / 2.0, 0.0];
    let got = ask(
        axis(),
        &square(),
        StopPlane {
            origin: [0.0, 0.0, 0.0],
            normal,
        },
    );
    assert!(
        matches!(got, SweepToPlane::ThroughAxis { attempts: [(a, true), (b, false)], .. }
            if (a - FRAC_PI_6).abs() < CLOSE && (b - 5.0 * PI / 6.0).abs() < CLOSE),
        "30° from the profile, then the long way back to the same plane"
    );
}

/// `y = 10` is parallel to XZ. The nearest point of an orbit is a quarter turn from the
/// profile plane, the same angle as a reachable offset: signed height is `r sin θ − 10`,
/// and `sin θ` is greatest at π/2. The profile starts at y = 0, on the negative side.
/// The caller trims that sweep; this function does not refuse a plane the orbit merely
/// stays short of, because a plane past the build limit is a different refusal.
#[test]
fn a_parallel_plane_beyond_the_outer_radius_is_a_quarter_turn_extremum() {
    let got = ask(
        axis(),
        &square(),
        StopPlane {
            origin: [0.0, 10.0, 0.0],
            normal: [0.0, 1.0, 0.0],
        },
    );
    assert!(
        matches!(got, SweepToPlane::Extremum(Extremum { radians, start_positive: false })
            if (radians - FRAC_PI_2).abs() < CLOSE),
        "y = 10 is still the quarter-turn extremum"
    );
}

/// A plane of constant z is parallel to the axis. Revolving about Z never changes z, so
/// the profile's height above the plane does not turn: there is no sweep that meets it.
#[test]
fn a_plane_normal_along_the_axis_is_out_of_reach() {
    let got = ask(
        axis(),
        &square(),
        StopPlane {
            origin: [0.0, 0.0, 1.0],
            normal: [0.0, 0.0, 1.0],
        },
    );
    assert!(
        matches!(got, SweepToPlane::OutOfReach),
        "z = 1 is parallel to the axis"
    );
}

/// The profile lies in XZ, which is `y = 0`. The stop is that same plane.
#[test]
fn the_profile_plane_itself_is_profile_in_plane() {
    let got = ask(
        axis(),
        &square(),
        StopPlane {
            origin: [0.0, 0.0, 0.0],
            normal: [0.0, 1.0, 0.0],
        },
    );
    assert!(
        matches!(got, SweepToPlane::ProfileInPlane),
        "the square already lies in y = 0"
    );
}

/// Sketch x is the distance to the Z axis. At x = 0 the square is a line on Z (sketch y runs
/// along world −Z).
#[test]
fn a_square_collapsed_onto_the_axis_is_on_axis() {
    let got = ask(
        axis(),
        &square_on_axis(),
        StopPlane {
            origin: [0.0, 0.0, 0.0],
            normal: [1.0, 0.0, 0.0],
        },
    );
    assert!(
        matches!(got, SweepToPlane::OnAxis),
        "the profile is a line on Z"
    );
}

/// An axis direction of zero defines no rotation.
#[test]
fn a_zero_axis_direction_is_invalid() {
    let got = ask(
        [0.0, 0.0],
        &square(),
        StopPlane {
            origin: [0.0, 0.0, 0.0],
            normal: [1.0, 0.0, 0.0],
        },
    );
    assert!(
        matches!(got, SweepToPlane::Invalid),
        "a zero axis direction"
    );
}

/// `y = 3` is parallel to XZ. Radii 2 and 4 straddle 3, so the plane is reachable. A point that
/// starts in XZ is as far toward the plane normal as its circle allows at a quarter turn. The
/// profile starts at y = 0, on the negative side of the plane (normal +Y).
#[test]
fn a_reachable_offset_plane_is_a_quarter_turn_extremum() {
    let got = ask(
        axis(),
        &square(),
        StopPlane {
            origin: [0.0, 3.0, 0.0],
            normal: [0.0, 1.0, 0.0],
        },
    );
    assert!(
        matches!(got, SweepToPlane::Extremum(Extremum { radians, start_positive: false })
            if (radians - FRAC_PI_2).abs() < CLOSE),
        "the quarter-turn extremum, starting on the negative side"
    );
}

fn faces(cap_origin: [f64; 3], cap_normal: [f64; 3], positive: bool) -> bool {
    sweep_end_cap_faces(
        cap_origin,
        cap_normal,
        [0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        positive,
        1e-6,
    )
}

/// Plane `y = 0`, normal +Y, tolerance 1e-6. A cap at `(1, 0, 0)` is on the plane. Normal +Y
/// faces the positive side only. Normal −Y faces the negative side. A point at `y = 1e-8` is
/// still within the tolerance.
#[test]
fn an_end_cap_on_the_plane_faces_only_its_own_side() {
    assert!(
        faces([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], true),
        "+Y faces the positive side"
    );
    assert!(
        !faces([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], false),
        "+Y does not face the negative side"
    );
    assert!(
        faces([1.0, 0.0, 0.0], [0.0, -1.0, 0.0], false),
        "−Y faces the negative side"
    );
    assert!(
        faces([1.0, 1e-8, 0.0], [0.0, 1.0, 0.0], true),
        "1e-8 is inside tolerance 1e-6"
    );
}

/// `y = 1e-4` is farther from the plane than tolerance 1e-6. Normal `(1e-6, 1, 0)` crossed with
/// `(0, 1, 0)` is `(0, 0, −1e-6)`, length 1e-6, which is greater than the parallel cutoff 1e-12,
/// so the cap is not along the plane normal even though the point is on the plane.
#[test]
fn an_end_cap_off_the_plane_or_not_parallel_does_not_count() {
    assert!(
        !faces([1.0, 1e-4, 0.0], [0.0, 1.0, 0.0], true),
        "1e-4 is outside tolerance 1e-6"
    );
    assert!(
        !faces([1.0, 0.0, 0.0], [1e-6, 1.0, 0.0], true),
        "cross length 1e-6 is not parallel"
    );
}

/// A NaN or an infinity in the cap, the plane or the tolerance is not a cap on the plane.
#[test]
fn a_non_finite_component_is_not_an_end_cap_on_the_plane() {
    let on = [1.0, 0.0, 0.0];
    let up = [0.0, 1.0, 0.0];
    let origin = [0.0, 0.0, 0.0];
    let tol = 1e-6;
    let refuse = |cap_origin: [f64; 3],
                  cap_normal: [f64; 3],
                  plane_origin: [f64; 3],
                  plane_normal: [f64; 3],
                  tol: f64| {
        assert!(!sweep_end_cap_faces(
            cap_origin,
            cap_normal,
            plane_origin,
            plane_normal,
            true,
            tol
        ));
        assert!(!sweep_end_cap_faces(
            cap_origin,
            cap_normal,
            plane_origin,
            plane_normal,
            false,
            tol
        ));
    };
    refuse([f64::NAN, 0.0, 0.0], up, origin, up, tol);
    refuse([0.0, f64::INFINITY, 0.0], up, origin, up, tol);
    refuse([0.0, 0.0, f64::NEG_INFINITY], up, origin, up, tol);
    refuse(on, [f64::NAN, 1.0, 0.0], origin, up, tol);
    refuse(on, [0.0, f64::INFINITY, 0.0], origin, up, tol);
    refuse(on, [0.0, 1.0, f64::NEG_INFINITY], origin, up, tol);
    refuse(on, up, [f64::NAN, 0.0, 0.0], up, tol);
    refuse(on, up, [0.0, f64::INFINITY, 0.0], up, tol);
    refuse(on, up, [0.0, 0.0, f64::NEG_INFINITY], up, tol);
    refuse(on, up, origin, [f64::NAN, 1.0, 0.0], tol);
    refuse(on, up, origin, [0.0, f64::INFINITY, 0.0], tol);
    refuse(on, up, origin, [0.0, 1.0, f64::NEG_INFINITY], tol);
    refuse(on, up, origin, up, f64::NAN);
    refuse(on, up, origin, up, f64::INFINITY);
    refuse(on, up, origin, up, f64::NEG_INFINITY);
}
