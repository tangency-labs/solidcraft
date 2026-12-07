use super::*;

const X: Vec3 = Vec3 { x: 1.0, y: 0.0, z: 0.0 };
const Z: Vec3 = Vec3 { x: 0.0, y: 0.0, z: 1.0 };

/// A cylinder of radius 20 on the Z axis through (80, 5, 0): it reaches from 60 to 100 along X, and
/// along a slanted direction square to Z its centre's offset less and plus 20.
#[test]
fn a_cylinder_reaches_its_radius_either_side_of_its_axis_along_a_direction_square_to_it() {
    let round = Round { origin: Vec3::new(80.0, 5.0, 0.0), axis: Z, radius: 20.0 };
    assert_eq!(round.reach_along(X), Ok(([60.0, 100.0], Z)));
    assert_eq!(Round { axis: Z * 3.0, ..round }.reach_along(X), Ok(([60.0, 100.0], Z)), "any length of axis");
    let slant = Vec3::new(0.6, 0.8, 0.0);
    let ([low, high], _) = round.reach_along(slant).unwrap();
    assert!((low - 32.0).abs() < 1e-12 && (high - 72.0).abs() < 1e-12, "{low} {high}");
    let along_axis = round.reach_along(Z).unwrap_err();
    assert!(along_axis.reason.contains("isn't square"), "{along_axis}");
    let tilted = Vec3::new(0.6, 0.0, 0.8);
    assert!(round.reach_along(tilted).is_err());
    let flat = Round { radius: 0.0, ..round };
    assert!(flat.reach_along(X).is_err());
    let lost = Round { origin: Vec3::new(f64::NAN, 0.0, 0.0), ..round };
    assert!(lost.reach_along(X).is_err());
    assert!(Round { axis: Vec3::new(0.0, 0.0, 0.0), ..round }.reach_along(X).is_err());
}

/// The tangent away from the other end: from a flat face at x = 0, the cylinder of radius 20 at
/// x = 80 bounds at x = 100 (the way +X); from one at x = 200, at x = 60 (the way -X). Either way
/// round of the direction gives the same tangent. An end level with the axis has no side away.
#[test]
fn a_cylinders_tangent_is_on_the_side_away_from_the_other_end() {
    let round = Round { origin: Vec3::new(80.0, 5.0, 3.0), axis: Z, radius: 20.0 };
    assert_eq!(round.tangent_away(X, Vec3::new(0.0, 7.0, 1.0), 1e-9), Ok((X, Vec3::new(100.0, 5.0, 3.0))));
    assert_eq!(round.tangent_away(-X, Vec3::new(0.0, 7.0, 1.0), 1e-9), Ok((X, Vec3::new(100.0, 5.0, 3.0))));
    assert_eq!(round.tangent_away(X, Vec3::new(200.0, 0.0, 0.0), 1e-9), Ok((-X, Vec3::new(60.0, 5.0, 3.0))));
    let level = round.tangent_away(X, Vec3::new(80.0, 50.0, 0.0), 1e-9).unwrap_err();
    assert!(level.reason.contains("level"), "{level}");
    assert!(round.tangent_away(Z, Vec3::new(0.0, 0.0, 0.0), 1e-9).is_err());
}
