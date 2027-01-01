//! Which side of a face something lies on, for a sheet of no thickness: how far points reach on each side of the
//! face's plane, and how far one direction leans along another. Directions are unit vectors.

use cad_values::Vec3;

use crate::vec_geom::Vec3Geom;

/// How far `points` reach along `normal` from the plane through `origin` square to it: the least and the greatest,
/// below zero behind the plane. `None` for no points.
#[must_use]
pub fn reach(points: &[Vec3], origin: Vec3, normal: Vec3) -> Option<[f64; 2]> {
    points
        .iter()
        .map(|&p| (p - origin).dot(normal))
        .fold(None, |so_far: Option<[f64; 2]>, d| {
            let [low, high] = so_far.unwrap_or([d, d]);
            Some([low.min(d), high.max(d)])
        })
}

/// How far the direction `v` leans along `way`: 1 the same way, 0 square to it, -1 against it.
#[must_use]
pub fn lean(v: Vec3, way: Vec3) -> f64 {
    v.dot(way)
}

/// Beside the point `at` of a fold between two faces that look along `on` and `up` there: the points `off` from it along the
/// second face, before the first one and behind it. The second face goes on from the fold through one of them. `None` where the
/// two look the same way.
#[must_use]
pub fn beside_fold(at: Vec3, on: Vec3, up: Vec3, off: f64) -> Option<[Vec3; 2]> {
    let way = (on - up * on.dot(up)).normalized()?;
    Some([at + way * off, at - way * off])
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A wall in x = 0 on a floor: 2 up and 2 down from the fold. One that leans 3 in 5 over it goes 0.6 x 5 = 3 across and 4 up.
    #[test]
    fn a_wall_goes_on_from_its_fold_w979zq() {
        let (at, floor) = (Vec3::new(0.0, 7.0, 0.0), Vec3::new(0.0, 0.0, 1.0));
        let near = |a: Vec3, b: Vec3| (a - b).length() < 1e-12;
        let [before, behind] = beside_fold(at, floor, Vec3::new(1.0, 0.0, 0.0), 2.0).unwrap();
        assert!(
            near(before, Vec3::new(0.0, 7.0, 2.0)) && near(behind, Vec3::new(0.0, 7.0, -2.0)),
            "{before:?} {behind:?}"
        );
        let [before, _] = beside_fold(at, floor, Vec3::new(0.8, 0.0, -0.6), 5.0).unwrap();
        assert!(near(before, Vec3::new(3.0, 7.0, 4.0)), "{before:?}");
        assert!(beside_fold(at, floor, floor, 1.0).is_none());
    }

    /// A floor from x = -30 to 50 under a wall at x = 0 that looks along +x: 30 behind it, 50 before it.
    #[test]
    fn a_floor_reaches_both_sides_of_a_wall_w874() {
        let floor = [Vec3::new(-30.0, 0.0, 0.0), Vec3::new(50.0, 9.0, 0.0)];
        let (origin, across) = (Vec3::new(0.0, 4.0, 0.0), Vec3::new(1.0, 0.0, 0.0));
        assert_eq!(reach(&floor, origin, across), Some([-30.0, 50.0]));
        assert_eq!(reach(&[], origin, across), None);
        assert_eq!(lean(across, Vec3::new(0.0, 0.0, 1.0)), 0.0);
    }
}
