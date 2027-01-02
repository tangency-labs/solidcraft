//! How a measured value reads in the Measure tool, on its labels in the view and in quick
//! measurement: rounded to Preferences › Length decimals or Angle decimals, as sizes are elsewhere in
//! the window. Copy gives the value itself, with every decimal that matters to modelling and no zeros
//! added (`1.4142135624 mm`), so that the text can be typed back into a field and makes the length that
//! was measured. The tooltip over a value shows what Copy gives.

use crate::SolveApp;
use cad_geom::det::DetMath;
use solidcraft_engine::doc::display_units::length_precision;
use solidcraft_engine::geom::LINEAR_TOL;

/// Decimals that tell two measured angles in degrees apart. Two directions that are nearly parallel
/// give their angle no better than to about a millionth of a degree, so a sixth would be rounding.
const ANGLE_PLACES: usize = 5;
/// Decimals that tell the X, Y and Z parts of two directions apart.
const DIRECTION_PLACES: usize = 6;
/// Decimals of a direction's parts shown, at least: it is no length, and with fewer it points elsewhere.
const DIRECTION_SHOWN: u8 = 3;
/// Decimals Copy gives past those that tell two values apart. For a length in millimetres that makes
/// ten, finer than the closest two points any check in SolidCraft tells apart (`EPS`, 1e-9 mm).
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
            Quantity::Degrees(angle) => Measured::degrees(angle, app.preferences.angle_decimals),
            Quantity::Position(at) => Measured::list(at.map(|v| Measured::mm(app, v, 1))),
            Quantity::Direction(part) => {
                let decimals = app.preferences.length_decimals.max(DIRECTION_SHOWN);
                let copied = |v| number(v, DIRECTION_PLACES.max(decimals.into()));
                Measured::list(part.map(|v| Measured { shown: rounded(v, decimals.into()), copied: copied(v) }))
            }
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

/// A measured value as it is shown, and as Copy and the tooltip over it give it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Measured {
    pub(crate) shown: String,
    pub(crate) copied: String,
}

impl Measured {
    /// A length, area (`power` 2), volume (3) or second moment of area (4) given in millimetres,
    /// in the design's unit.
    pub(crate) fn mm(app: &SolveApp, v: f64, power: i32) -> Measured {
        in_unit(v, power, &app.session.doc.units, app.preferences.length_decimals)
    }

    /// The same value in Measure's second unit alone ([`crate::prefs::dual_measure_unit`]).
    fn second_unit(app: &SolveApp, v: f64, power: i32) -> Measured {
        in_unit(v, power, crate::prefs::dual_measure_unit(app), app.preferences.length_decimals)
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
    fn degrees(angle: f64, decimals: u8) -> Measured {
        let decimals = decimals.min(6).into();
        Measured { shown: rounded(angle, decimals), copied: number(angle, ANGLE_PLACES.max(decimals)) }.with(|text| format!("{text}°"))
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

/// `v`, in millimetres to `power`, in `units`, shown with the length precision of `decimals`.
fn in_unit(v: f64, power: i32, units: &str, decimals: u8) -> Measured {
    let (scale, unit) = crate::prefs::unit_scale(units);
    let scale = scale.det_powi(power);
    let raised = match power {
        2 => "²",
        3 => "³",
        4 => "⁴",
        _ => "",
    };
    let value = v * scale;
    let decimals = length_precision(value, units, decimals);
    // A digit that is shown is copied too, however little it means.
    let copied = number(value, places(smallest_step(v, power) * scale).max(decimals));
    Measured { shown: rounded(value, decimals), copied }.with(|text| format!("{text} {unit}{raised}"))
}

/// `value` with `decimals` decimals; one that rounds to zero has no sign.
fn rounded(value: f64, decimals: usize) -> String {
    let text = format!("{value:.decimals$}");
    match text.strip_prefix('-') {
        Some(zero) if zero.bytes().all(|c| matches!(c, b'0' | b'.')) => zero.to_owned(),
        _ => text,
    }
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

/// `value` itself, with the decimals it has and no more. `places` decimals tell two values apart: a
/// value that needs fewer is that short number (19.9999999 mm is 20 mm), and one that goes on past them
/// has [`COPIED_MORE`] more.
fn number(value: f64, places: usize) -> String {
    if !value.is_finite() {
        return value.to_string();
    }
    let places = held(value, places);
    let short = trimmed(&format!("{value:.places$}"));
    let decimals = short.split_once('.').map_or(0, |(_, decimals)| decimals.len());
    // At least two places to spare: the value is that short number, to within half of the smallest
    // step. A number that uses them all is the value only when nothing but rounding is left between
    // them, or when a double holds no more of its digits.
    let more = held(value, places + COPIED_MORE);
    let rounding = 0.01 * 10f64.det_powi(-i32::try_from(places).unwrap_or(0));
    if decimals + 2 <= places || more == places || short.parse::<f64>().is_ok_and(|short| (value - short).abs() <= rounding) {
        return short;
    }
    trimmed(&format!("{value:.more$}"))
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
    use super::{DIRECTION_PLACES, Measured, in_unit, number, rounded};
    use std::f64::consts::{PI, SQRT_2};

    fn shown_and_copied(m: &Measured) -> (&str, &str) {
        (&m.shown, &m.copied)
    }

    /// Shown to the length decimals, copied as the value itself.
    #[test]
    fn a_length_is_shown_rounded_and_copied_whole() {
        for (mm, units, decimals, shown, copied) in [
            (10.0, "mm", 2, "10.00 mm", "10 mm"),
            (1.2, "mm", 2, "1.20 mm", "1.2 mm"),
            (0.1 + 0.2, "mm", 2, "0.30 mm", "0.3 mm"),
            (12.345678, "mm", 2, "12.35 mm", "12.345678 mm"),
            (SQRT_2, "mm", 2, "1.41 mm", "1.4142135624 mm"),
            (-SQRT_2, "mm", 3, "-1.414 mm", "-1.4142135624 mm"),
            (20.0 / 3.0, "mm", 0, "7 mm", "6.6666666667 mm"),
            // A millionth of a millimetre is the seventh decimal of a centimetre and the ninth of a metre.
            (SQRT_2, "cm", 2, "0.14 cm", "0.14142135624 cm"),
            (SQRT_2, "m", 4, "0.0014 m", "0.0014142135624 m"),
            // An inch keeps the digits it has everywhere else.
            (6.5, "in", 2, "0.2559 in", "0.255905511811 in"),
            (25.4, "in", 2, "1.000 in", "1 in"),
        ] {
            assert_eq!(shown_and_copied(&in_unit(mm, 1, units, decimals)), (shown, copied), "{mm} {units} at {decimals}");
        }
    }

    #[test]
    fn nothing_is_shown_as_minus_zero() {
        for mm in [0.0, -0.0, -3e-7] {
            assert_eq!(shown_and_copied(&in_unit(mm, 1, "mm", 2)), ("0.00 mm", "0 mm"), "{mm}");
        }
        // Shown as zero, it still copies as what it is.
        assert_eq!(shown_and_copied(&in_unit(-0.001, 1, "mm", 2)), ("0.00 mm", "-0.001 mm"));
        assert_eq!(rounded(-0.4, 0), "0");
        assert_eq!(rounded(-0.6, 0), "-1");
    }

    #[test]
    fn a_difference_too_small_to_tell_apart_is_not_copied() {
        for (mm, text) in [(19.9999999, "20 mm"), (20.0000001, "20 mm"), (3e-7, "0 mm"), (1.2 + 1e-7, "1.2 mm")] {
            assert_eq!(in_unit(mm, 1, "mm", 2).copied, text, "{mm}");
        }
        // Two points this far apart are two points.
        assert_eq!(in_unit(20.000001, 1, "mm", 2).copied, "20.000001 mm");
    }

    #[test]
    fn an_area_is_known_to_what_a_millionth_of_a_millimetre_makes_of_it() {
        for (value, power, units, shown, copied) in [
            (1200.0, 2, "mm", "1200.00 mm²", "1200 mm²"),
            (645.16, 2, "in", "1.000 in²", "1 in²"),
            (16387.064, 3, "in", "1.000 in³", "1 in³"),
            // 2 × 8.86 mm × 0.000001 mm: the fifth decimal, and four more.
            (25.0 * PI, 2, "mm", "78.54 mm²", "78.53981634 mm²"),
            // Rounding left in a second moment that is zero by symmetry.
            (-2e-10, 4, "mm", "0.00 mm⁴", "0 mm⁴"),
        ] {
            assert_eq!(shown_and_copied(&in_unit(value, power, units, 2)), (shown, copied), "{value} mm^{power} in {units}");
        }
    }

    #[test]
    fn angles_and_directions_follow_the_same_rule() {
        assert_eq!(shown_and_copied(&Measured::degrees(30.0, 1)), ("30.0°", "30°"));
        assert_eq!(shown_and_copied(&Measured::degrees(90.0 - 1e-13, 0)), ("90°", "90°"));
        // What an arc cosine leaves of two parallel edges.
        assert_eq!(Measured::degrees(1.2e-6, 1).copied, "0°");
        assert_eq!(shown_and_copied(&Measured::degrees(126.869_897_645_844, 2)), ("126.87°", "126.869897646°"));
        assert_eq!(number(SQRT_2 / 2.0, DIRECTION_PLACES), "0.7071067812");
        assert_eq!([1.0, -1e-17, 0.5].map(|v| number(v, DIRECTION_PLACES)), ["1", "0", "0.5"]);
    }

    /// With the decimals of the preferences turned up, a digit that shows is in the copy as well.
    #[test]
    fn the_copy_is_never_less_precise_than_what_is_shown() {
        assert_eq!(shown_and_copied(&Measured::degrees(30.000_004, 6)), ("30.000004°", "30.000004°"));
        assert_eq!(shown_and_copied(&Measured::degrees(30.000_004, 1)), ("30.0°", "30°"));
        for (value, power, decimals, shown, copied) in [
            (1_200.000_001, 2, 6, "1200.000001 mm²", "1200.000001 mm²"),
            (1_200.000_001, 2, 2, "1200.00 mm²", "1200 mm²"),
            (20.000_000_1, 1, 8, "20.00000010 mm", "20.0000001 mm"),
            (20.0, 1, 8, "20.00000000 mm", "20 mm"),
        ] {
            assert_eq!(shown_and_copied(&in_unit(value, power, "mm", decimals)), (shown, copied), "{value} mm^{power} at {decimals}");
        }
    }

    #[test]
    fn a_number_never_has_more_digits_than_a_double_holds() {
        assert_eq!(number(123_456_789_012.345_67, 6), "123456789012.346");
        assert_eq!(number(1e300, 6).len(), 301);
        for value in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY, f64::MAX, f64::MIN_POSITIVE] {
            assert!(!number(value, 6).is_empty() && !rounded(value, 2).is_empty(), "{value}");
        }
    }
}
