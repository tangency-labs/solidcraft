//! A welding symbol's constructions, for the symbol drawing.
//!
//! The geometry is [`crate::weld_symbol`]'s, on plain plane values; this module names it for
//! the drawing.

pub use crate::weld_symbol::{Refused, Result, WeldContour, toes_blended_mark, v_groove_height, weld_contour_mark};

#[cfg(test)]
mod tests {
    use super::*;
    use cad_values::Vec2;

    #[test]
    fn refusals_are_errors() {
        let (t, n) = (Vec2::new(1.0, 0.0), Vec2::new(0.0, 1.0));
        assert!(weld_contour_mark(Vec2::ZERO, t, n, f64::NAN, WeldContour::Flush).is_err());
        assert!(weld_contour_mark(Vec2::ZERO, t, t, 1.0, WeldContour::Flush).is_err());
        assert!(v_groove_height(-1.0).is_err());
    }
}
