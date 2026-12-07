//! A flat pattern view's bend note on paper (RFC 0025 §4.6): which way it runs along its bend
//! line, as the flat DXF writes its BEND_NOTES layer.

use solidcraft_math::{Vec2, Vec2Geom};

/// The unit direction a bend note runs in along the bend line from `a` to `b` on paper, read from
/// below or from the right: the line's own direction, or the opposite one when that points left or
/// straight down. None when the two ends are the same.
pub fn reading_way(a: Vec2, b: Vec2) -> Option<Vec2> {
    let along = (b - a).normalized()?;
    Some(if along.x < -1e-9 || (along.x.abs() <= 1e-9 && along.y < 0.0) { -along } else { along })
}

#[cfg(test)]
#[path = "bend_note_tests.rs"]
mod tests;
