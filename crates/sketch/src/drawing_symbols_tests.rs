//! The drawing symbols against the faces that draw them on paper.

use super::*;
use crate::fonts::{drawing_symbols, font_data};
use crate::text::{TextMetrics, TextStyle};

const ALL: [&str; 11] = [DIAMETER, RADIUS, SPHERICAL_DIAMETER, SPHERICAL_RADIUS, SQUARE, DEGREES, PLUS_MINUS, TIMES, DEPTH, COUNTERBORE, COUNTERSINK];

/// The built-in font draws every symbol but those the bundled face is there for, and the bundled
/// face draws each of those: no symbol a drawing writes comes out as a missing-glyph box.
#[test]
fn every_drawing_symbol_has_a_face_that_draws_it() {
    let style = TextStyle::default();
    let builtin = font_data(None).unwrap();
    let builtin = TextMetrics::new(&builtin, &style).unwrap();
    let bundled = drawing_symbols();
    let bundled = TextMetrics::new(&bundled, &style).unwrap();
    for symbol in ALL {
        let face = if FROM_THE_BUNDLED_FACE.contains(&symbol) { &bundled } else { &builtin };
        assert_eq!(face.missing(symbol), Vec::<char>::new(), "{symbol}");
    }
}

/// The bundled face is there only for symbols the built-in font lacks.
#[test]
fn the_bundled_face_is_kept_for_symbols_the_built_in_font_lacks() {
    let style = TextStyle::default();
    let builtin = font_data(None).unwrap();
    let builtin = TextMetrics::new(&builtin, &style).unwrap();
    for symbol in FROM_THE_BUNDLED_FACE {
        assert_eq!(builtin.missing(symbol).len(), symbol.chars().count(), "{symbol}");
    }
}

/// The spherical forms are the plain ones with an S before them.
#[test]
fn a_spherical_symbol_is_s_before_the_plain_one() {
    assert_eq!(SPHERICAL_DIAMETER, format!("S{DIAMETER}"));
    assert_eq!(SPHERICAL_RADIUS, format!("S{RADIUS}"));
}
