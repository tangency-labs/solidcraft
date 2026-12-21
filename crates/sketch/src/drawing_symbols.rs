//! The symbols a drawing writes in its text: dimension labels, tolerances and hole callouts take
//! them from here, and the paper lettering draws the few that most fonts lack from the bundled
//! drawing-symbol face. One list, so what a drawing writes and what its paper can draw agree.

/// Ø (U+00D8), the letter, not the diameter sign U+2300: the bundled fonts lack U+2300, so it would
/// print as a missing glyph.
pub const DIAMETER: &str = "Ø";
pub const RADIUS: &str = "R";
pub const SPHERICAL_DIAMETER: &str = "SØ";
pub const SPHERICAL_RADIUS: &str = "SR";
pub const SQUARE: &str = "□";
pub const DEGREES: &str = "°";
pub const PLUS_MINUS: &str = "±";
pub const TIMES: &str = "×";
pub const DEPTH: &str = "↧";
pub const COUNTERBORE: &str = "⌴";
pub const COUNTERSINK: &str = "⌵";

/// The symbols few fonts draw: on paper the bundled drawing-symbol face sets them when the text's
/// own font and the system's fallbacks have no glyph for them.
pub(crate) const FROM_THE_BUNDLED_FACE: [&str; 3] = [DEPTH, COUNTERBORE, COUNTERSINK];

#[cfg(test)]
#[path = "drawing_symbols_tests.rs"]
mod tests;
