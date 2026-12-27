//! A miss of a target seen along a line of sight: how much of it shows, and how much runs along
//! the line, where the viewer sees nothing of it.

use cad_values::Vec3;

use crate::vec_geom::Vec3Geom as _;

/// The unit direction of a line of sight that runs along `dir`; `None` for a `dir` without one.
pub fn sight(dir: Vec3) -> Option<Vec3> {
    dir.normalized()
}

/// The miss `d` with its part along the unit direction `sight` counted `weight` times: 1 leaves
/// it as it is, 0 leaves only what runs across the line.
pub fn weighed_along(d: Vec3, sight: Vec3, weight: f64) -> Vec3 {
    d - sight * (d.dot(sight) * (1.0 - weight))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only the part along a tilted line is weighed; the part across it stays whole.
    #[test]
    fn a_miss_is_weighed_only_along_the_line() {
        let line = sight(Vec3::new(3.0, 0.0, 4.0)).unwrap();
        let across = Vec3::new(4.0, 2.0, -3.0);
        let d = across + line * 10.0;
        for (weight, left) in [(1.0, 10.0), (0.02, 0.2), (0.0, 0.0)] {
            let miss = weighed_along(d, line, weight) - (across + line * left);
            assert!(miss.dot(miss) < 1e-24, "weight {weight}: {miss:?}");
        }
    }

    /// A direction of no length gives no line.
    #[test]
    fn no_direction_has_no_line() {
        assert!(sight(Vec3::ZERO).is_none());
    }
}
