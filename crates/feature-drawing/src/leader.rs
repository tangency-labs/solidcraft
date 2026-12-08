//! A leader's arrowhead on paper: which way it points, for a note's inspect reply to say as the
//! arrowhead is drawn.

use solidcraft_math::{Vec2, Vec2Geom};

/// The unit direction an arrowhead at `tip` points in, on a leader whose next point is `next`: from
/// `next` to `tip`, as [`solidcraft_geom::paper::annotate::Terminator::place`] lays the arrowhead.
/// None when the two points are the same.
pub fn arrow_direction(tip: Vec2, next: Vec2) -> Option<Vec2> {
    (tip - next).normalized()
}

#[cfg(test)]
#[path = "leader_tests.rs"]
mod tests;
