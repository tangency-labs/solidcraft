//! The angle a picked plane or direction asks of a section carried along a path: read in the plane
//! square to the path, on the section's axes (`x = up × along`, `y` the up square to the path). On
//! plain numbers.

use crate::det;
use crate::vector::{cross, dot, length, unit};

type P3 = [f64; 3];

/// The sine of the angle under which two directions are one line.
const PARALLEL: f64 = 1e-9;

/// The unit way in which a plane with the unit `normal` crosses the plane square to the unit
/// `along`; `None` where the two planes are parallel.
#[must_use]
pub fn crossing(along: P3, normal: P3) -> Option<P3> {
    let way = cross(along, normal);
    if length(way) > PARALLEL {
        unit(way)
    } else {
        None
    }
}

/// The direction `way` seen along the path, as a unit `[x, y]` on the section's axes. `None` where
/// it runs along the path, or `up` does, or one of them has no length.
#[must_use]
pub fn in_section(along: P3, up: P3, way: P3) -> Option<[f64; 2]> {
    let (along, way) = (unit(along)?, unit(way)?);
    let across = cross(unit(up)?, along);
    if length(across) <= PARALLEL {
        return None;
    }
    let x = unit(across)?;
    let seen = [dot(way, x), dot(way, cross(along, x))];
    let size = det::hypot(seen[0], seen[1]);
    (size > PARALLEL).then(|| seen.map(|c| c / size))
}

/// The angle in radians, 0 to a half turn, from the leg along `x` (`side` 1, or -1 for the other
/// way) to the line of `way`, on the side of `y` that `lift` (1 or -1) names.
#[must_use]
pub fn leg_angle([x, y]: [f64; 2], side: f64, lift: f64) -> f64 {
    let turned = if y * lift < 0.0 { -1.0 } else { 1.0 };
    det::atan2(y.abs(), x * side * turned)
}

/// The angle in radians, 0 to a quarter turn, between the line of `way` and `y`: a groove flank's
/// from square to the plates.
#[must_use]
pub fn flank_angle([x, y]: [f64; 2]) -> f64 {
    det::atan2(x.abs(), y.abs())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vector::scaled;

    const X: P3 = [1.0, 0.0, 0.0];
    const Z: P3 = [0.0, 0.0, 1.0];

    /// Along x with z up the section's x is z × x = y. A plane through the path tilted 60 degrees
    /// from y has the normal (0, -sin 60, cos 60) and crosses the section along (cos 60, sin 60): 60
    /// degrees from the leg along y, 120 from the one the other way or from y to the line's lower
    /// end, 60 again with both; and 30 from square.
    #[test]
    fn a_plane_through_the_path_gives_its_own_tilt() {
        let (sin, cos) = (0.866_025_403_784_438_6, 0.5);
        let way = crossing(X, [0.0, -sin, cos]).unwrap();
        let seen = in_section(X, Z, way).unwrap();
        for (side, lift, degrees) in [
            (1.0, 1.0, 60.0),
            (-1.0, 1.0, 120.0),
            (1.0, -1.0, 120.0),
            (-1.0, -1.0, 60.0),
        ] {
            let got: f64 = leg_angle(seen, side, lift);
            assert!(
                (got.to_degrees() - degrees).abs() < 1e-9,
                "{side} {lift}: {got}"
            );
        }
        assert!((flank_angle(seen).to_degrees() - 30.0).abs() < 1e-9);
        // a direction leaning along the path too is seen the same
        let leaning = in_section(scaled(X, 40.0), Z, [5.0, cos, sin]).unwrap();
        assert!((leg_angle(leaning, 1.0, 1.0).to_degrees() - 60.0).abs() < 1e-9);
    }

    /// The plane square to the path crosses the section nowhere, and the path itself is a point there.
    #[test]
    fn a_pick_square_to_the_section_has_no_angle() {
        assert_eq!(crossing(X, X), None);
        assert_eq!(in_section(X, Z, X), None);
        assert_eq!(in_section(X, X, Z), None);
    }
}
