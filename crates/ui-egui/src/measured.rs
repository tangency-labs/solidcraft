//! How a measured value reads in the Measure tool, on its labels in the view and in quick
//! measurement: with every decimal that matters to modelling, whatever Preferences › Length decimals
//! is. A value that needs fewer shows only those (`10 mm`, `1.2 mm`), and Copy gives the same text.
//! One that goes on past them is rounded there and ends in "…" (`1.414214… mm`); Copy gives
//! [`COPIED_MORE`] more, with no "…", so that the text can be typed back into a field and makes the
//! length that was measured (`1.4142135624 mm`).

use crate::SolveApp;
use cad_geom::det::DetMath;
use solidcraft_engine::geom::LINEAR_TOL;

/// Decimals of a measured angle in degrees. Two directions that are nearly parallel give their
/// angle no better than to about a millionth of a degree, so a sixth would be rounding.
const ANGLE_PLACES: usize = 5;
/// Decimals of a direction's X, Y and Z parts.
const DIRECTION_PLACES: usize = 6;
/// Decimals Copy adds to those shown. For a length in millimetres that makes ten, finer than the
/// closest two points any check in SolidCraft tells apart (`EPS`, 1e-9 mm).
const COPIED_MORE: usize = 4;

/// A measured value: what its numbers are, before they are written in a unit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Quantity {
    /// Millimetres to a power: a length, an area, a volume or a second moment of area.
    Mm(f64, i32),
    Degrees(f64),
    /// A place in the design, in millimetres.
    Position([f64; 3]),
    /// A unit direction, which has no unit.
    Direction([f64; 3]),
    /// No value: the row's name says it all ("Uneven spacing").
    Nothing,
}

impl Quantity {
    /// In the design's unit; a place's or a direction's X, Y and Z on one line.
    pub(crate) fn measured(self, app: &SolveApp) -> Measured {
        match self {
            Quantity::Mm(v, power) => Measured::mm(app, v, power),
            Quantity::Degrees(angle) => Measured::degrees(angle),
            Quantity::Position(at) => Measured::list(at.map(|v| Measured::mm(app, v, 1))),
            Quantity::Direction(part) => Measured::list(part.map(|v| number(v, DIRECTION_PLACES))),
            Quantity::Nothing => Measured::default(),
        }
    }

    /// In Measure's second unit ([`crate::prefs::dual_measure_unit`]); an angle and a direction have none.
    pub(crate) fn second_unit(self, app: &SolveApp) -> Option<Measured> {
        match self {
            Quantity::Mm(v, power) => Some(Measured::second_unit(app, v, power)),
            Quantity::Position(at) => Some(Measured::list(at.map(|v| Measured::second_unit(app, v, 1)))),
            Quantity::Degrees(_) | Quantity::Direction(_) | Quantity::Nothing => None,
        }
    }
}

/// A measured value as it is shown, and as Copy gives it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Measured {
    pub(crate) shown: String,
    pub(crate) copied: String,
}

impl Measured {
    /// A length, area (`power` 2), volume (3) or second moment of area (4) given in millimetres,
    /// in the design's unit.
    pub(crate) fn mm(app: &SolveApp, v: f64, power: i32) -> Measured {
        in_unit(v, power, &app.session.doc.units)
    }

    /// The same value in Measure's second unit alone ([`crate::prefs::dual_measure_unit`]).
    fn second_unit(app: &SolveApp, v: f64, power: i32) -> Measured {
        in_unit(v, power, crate::prefs::dual_measure_unit(app))
    }

    /// [`Measured::mm`], with the second unit after it in brackets when `dual`.
    pub(crate) fn mm_dual(app: &SolveApp, v: f64, power: i32, dual: bool) -> Measured {
        let first = Measured::mm(app, v, power);
        if !dual {
            return first;
        }
        let second = Measured::second_unit(app, v, power);
        Measured { shown: format!("{} [{}]", first.shown, second.shown), copied: format!("{} [{}]", first.copied, second.copied) }
    }

    /// An angle in degrees.
    fn degrees(angle: f64) -> Measured {
        number(angle, ANGLE_PLACES).with(|text| format!("{text}°"))
    }

    /// Several values on one line: a position's X, Y and Z.
    fn list(values: impl IntoIterator<Item = Measured>) -> Measured {
        let (shown, copied): (Vec<_>, Vec<_>) = values.into_iter().map(|m| (m.shown, m.copied)).unzip();
        Measured { shown: shown.join(", "), copied: copied.join(", ") }
    }

    /// Both texts changed by `f`: a unit or a mark added.
    pub(crate) fn with(self, f: impl Fn(&str) -> String) -> Measured {
        Measured { shown: f(&self.shown), copied: f(&self.copied) }
    }
}

/// `v`, in millimetres to `power`, in `units`.
fn in_unit(v: f64, power: i32, units: &str) -> Measured {
    let (scale, unit) = crate::prefs::unit_scale(units);
    let scale = scale.det_powi(power);
    let raised = match power {
        2 => "²",
        3 => "³",
        4 => "⁴",
        _ => "",
    };
    number(v * scale, places(smallest_step(v, power) * scale)).with(|text| format!("{text} {unit}{raised}"))
}

/// The smallest change of `v`, in millimetres to `power`, that means anything. Points nearer than
/// [`LINEAR_TOL`] are one point to SolidCraft, so a length is known to that; an area, a volume or a
/// second moment of area is known to what that much of a change to its size makes of it. One
/// smaller than a 1 mm shape's is known no better than that shape's, so rounding left in a second
/// moment that should be zero is not shown.
fn smallest_step(v: f64, power: i32) -> f64 {
    let size = v.abs().det_powf(1.0 / f64::from(power.max(1))).max(1.0);
    LINEAR_TOL * f64::from(power.max(1)) * size.det_powi(power - 1)
}

/// The decimals that reach `step`, at most 12.
fn places(step: f64) -> usize {
    (0..12u8).find(|p| 10f64.det_powi(-i32::from(*p)) <= step * (1.0 + 1e-9)).unwrap_or(12).into()
}

/// `value` shown with at most `places` decimals.
fn number(value: f64, places: usize) -> Measured {
    if !value.is_finite() {
        return Measured { shown: value.to_string(), copied: value.to_string() };
    }
    let places = held(value, places);
    let short = trimmed(&format!("{value:.places$}"));
    let decimals = short.split_once('.').map_or(0, |(_, decimals)| decimals.len());
    // At least two places to spare: the value is that short number, to within half of the smallest
    // step (19.9999999 mm is 20 mm). A number that uses them all is the value only when nothing but
    // rounding is left between them, or when a double holds no more of its digits.
    let more = held(value, places + COPIED_MORE);
    let rounding = 0.01 * 10f64.det_powi(-i32::try_from(places).unwrap_or(0));
    if decimals + 2 <= places || more == places || short.parse::<f64>().is_ok_and(|short| (value - short).abs() <= rounding) {
        return Measured { shown: short.clone(), copied: short };
    }
    // Rounded with the zeros that end it: `1.234560…` goes on, where `1.23456` would be the value.
    Measured { shown: format!("{value:.places$}…"), copied: trimmed(&format!("{value:.more$}")) }
}

/// As many of `places` decimals as a double holds of `value`: it has 15 whole digits, and a decimal
/// past them is rounding, not measurement.
fn held(value: f64, places: usize) -> usize {
    let mut places = places;
    let mut step = 10f64.det_powi(-i32::try_from(places).unwrap_or(0));
    while places > 0 && value.abs() >= step * 1e15 {
        places -= 1;
        step *= 10.0;
    }
    places
}

/// A number's text without the zeros that end its decimals, and never "-0".
fn trimmed(text: &str) -> String {
    let text = if text.contains('.') { text.trim_end_matches('0').trim_end_matches('.') } else { text };
    if text == "-0" { "0".into() } else { text.into() }
}

#[cfg(test)]
mod tests {
    use super::{DIRECTION_PLACES, Measured, in_unit, number};
    use cad_geom::det::DetMath;
    use std::f64::consts::{PI, SQRT_2};

    fn shown_and_copied(m: &Measured) -> (&str, &str) {
        (&m.shown, &m.copied)
    }

    #[test]
    fn a_length_shows_its_own_decimals_and_no_padding() {
        for (mm, text) in [
            (10.0, "10 mm"),
            (1.2, "1.2 mm"),
            (0.1 + 0.2, "0.3 mm"),
            (-99.56, "-99.56 mm"),
            (12.345678, "12.345678 mm"),
            (100.0, "100 mm"),
            (0.0, "0 mm"),
            (-0.0, "0 mm"),
        ] {
            assert_eq!(shown_and_copied(&in_unit(mm, 1, "mm")), (text, text), "{mm}");
        }
    }

    #[test]
    fn a_length_that_goes_on_is_shown_rounded_and_copied_further() {
        for (mm, units, shown, copied) in [
            (SQRT_2, "mm", "1.414214… mm", "1.4142135624 mm"),
            (-SQRT_2, "mm", "-1.414214… mm", "-1.4142135624 mm"),
            (20.0 / 3.0, "mm", "6.666667… mm", "6.6666666667 mm"),
            // A millionth of a millimetre is the seventh decimal of a centimetre, the ninth of a
            // metre and between the seventh and eighth of an inch.
            (SQRT_2, "cm", "0.1414214… cm", "0.14142135624 cm"),
            (SQRT_2, "m", "0.001414214… m", "0.0014142135624 m"),
            (6.5, "in", "0.25590551… in", "0.255905511811 in"),
        ] {
            assert_eq!(shown_and_copied(&in_unit(mm, 1, units)), (shown, copied), "{mm} {units}");
        }
    }

    #[test]
    fn a_difference_too_small_to_tell_apart_is_not_shown() {
        for (mm, text) in [(19.9999999, "20 mm"), (20.0000001, "20 mm"), (3e-7, "0 mm"), (-3e-7, "0 mm"), (1.2 + 1e-7, "1.2 mm")] {
            assert_eq!(shown_and_copied(&in_unit(mm, 1, "mm")), (text, text), "{mm}");
        }
        // Two points this far apart are two points.
        assert_eq!(in_unit(20.000001, 1, "mm").shown, "20.000001 mm");
    }

    #[test]
    fn an_area_is_known_to_what_a_millionth_of_a_millimetre_makes_of_it() {
        for (value, power, units, shown, copied) in [
            (1200.0, 2, "mm", "1200 mm²", "1200 mm²"),
            (645.16, 2, "in", "1 in²", "1 in²"),
            (16387.064, 3, "in", "1 in³", "1 in³"),
            // 2 × 8.86 mm × 0.000001 mm: the fifth decimal.
            (25.0 * PI, 2, "mm", "78.53982… mm²", "78.53981634 mm²"),
            // Rounding left in a second moment that is zero by symmetry.
            (-2e-10, 4, "mm", "0 mm⁴", "0 mm⁴"),
        ] {
            assert_eq!(shown_and_copied(&in_unit(value, power, units)), (shown, copied), "{value} mm^{power} in {units}");
        }
    }

    #[test]
    fn angles_and_directions_follow_the_same_rule() {
        assert_eq!(Measured::degrees(30.0).shown, "30°");
        assert_eq!(Measured::degrees(90.0 - 1e-13).shown, "90°");
        // What an arc cosine leaves of two parallel edges.
        assert_eq!(Measured::degrees(1.2e-6).shown, "0°");
        assert_eq!(shown_and_copied(&Measured::degrees(126.869_897_645_844)), ("126.86990…°", "126.869897646°"));
        assert_eq!(shown_and_copied(&number(SQRT_2 / 2.0, DIRECTION_PLACES)), ("0.707107…", "0.7071067812"));
        assert_eq!(Measured::list([1.0, -1e-17, 0.5].map(|v| number(v, DIRECTION_PLACES))).copied, "1, 0, 0.5");
    }

    /// What is copied is what is shown, or what is shown is the copied number rounded.
    #[test]
    fn the_shown_number_is_the_copied_one_rounded() {
        for i in 1..4000 {
            let value = f64::from(i).sqrt() * [1.0, 0.001, 37.0, 1e4][i as usize % 4];
            for places in [5, 6, 8] {
                let m = number(value, places);
                let Some(shown) = m.shown.strip_suffix('…') else {
                    assert_eq!(m.shown, m.copied, "{value}");
                    continue;
                };
                // Nearer than half of the last decimal shown: rounded, not cut.
                let half = 0.5 * 0.1f64.det_powi(shown.split_once('.').map_or(0, |(_, decimals)| decimals.len()) as i32);
                let apart = (shown.parse::<f64>().unwrap() - m.copied.parse::<f64>().unwrap()).abs();
                assert!(apart <= half * 1.01, "{value}: {m:?}");
            }
        }
    }

    #[test]
    fn a_number_never_shows_more_digits_than_a_double_holds() {
        assert_eq!(shown_and_copied(&number(123_456_789_012.345_67, 6)), ("123456789012.346", "123456789012.346"));
        assert_eq!(number(1e300, 6).copied.len(), 301);
        for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, f64::MAX, f64::MIN_POSITIVE] {
            assert!(!number(value, 6).shown.is_empty(), "{value}");
        }
    }
}
