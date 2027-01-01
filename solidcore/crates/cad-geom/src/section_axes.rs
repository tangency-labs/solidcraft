//! The way halfway between two in the plane of a section.

use cad_values::Vec2;

use crate::prelude::*;

/// The unit way of `a` and `b` together, each pulling by its length: halfway between two of one
/// length. Not a number where they cancel out.
#[must_use]
pub fn halfway(a: Vec2, b: Vec2) -> Vec2 {
    let way = a + b;
    way * (1.0 / way.len())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// (3, 0) + (0, 4) = (3, 4), 5 long: (0.6, 0.8).
    #[test]
    fn two_ways_together_are_their_sum_s_way() {
        let way = halfway(Vec2::new(3.0, 0.0), Vec2::new(0.0, 4.0));
        assert!(way.dist(Vec2::new(0.6, 0.8)) < 1e-12);
        assert!(!halfway(Vec2::X, -Vec2::X).is_finite());
    }
}
