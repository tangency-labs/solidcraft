//! How two sheet-metal flanges meet when one stands square and the other does not.
//!
//! Not upstream (SolidCraft's sheet corner, the part that is plain geometry).
//!
//! Deviations: none (no upstream counterpart). No recursion.

use cad_values::Vec2;

use crate::vec_geom::Vec2Geom;

/// Sine of the angle between the meeting line `m` and the bend `dir`, in one panel's flat
/// chart. `dir` is a unit vector, as a bend's direction is. `None` when `m` has no length.
#[must_use]
pub fn meeting_lean(m: Vec2, dir: Vec2) -> Option<f64> {
    m.normalized().map(|u| u.cross(dir).abs())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_meeting_line_square_to_a_unit_bend_leans_by_one() {
        let square = meeting_lean(Vec2::new(0.0, 2.0), Vec2::X).expect("a line has a lean");
        assert!((square - 1.0).abs() < 1e-12, "{square}");
        // 45° off the bend: the sine is 1/√2.
        let half = std::f64::consts::FRAC_1_SQRT_2;
        let slant = meeting_lean(Vec2::new(1.0, 1.0), Vec2::X).expect("a line has a lean");
        assert!((slant - half).abs() < 1e-12, "{slant}");
        assert!(meeting_lean(Vec2::ZERO, Vec2::X).is_none());
    }
}
