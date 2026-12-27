//! How a drawing writes the length of a dimension: as a decimal number (the default, and the only
//! way before this existed), or as fractional inches such as `1 3/8`, rounded to the nearest
//! 1/2, 1/4, 1/8, 1/16, 1/32 or 1/64.
//!
//! The fraction applies only where the drawing's length unit is the inch. In any other unit, and
//! for an angle, a dimension is written as a decimal as before. The decimal path is not in this
//! file: [`super::dimension::reading_label`] runs it unchanged unless the format asks for a fraction.

use serde::Deserialize;

/// The denominators a fractional dimension may round to: halves down to sixty-fourths.
pub const DENOMINATORS: [u8; 6] = [2, 4, 8, 16, 32, 64];

/// The denominator a drawing gets when it is switched to fractional inches without naming one.
pub const DEFAULT_DENOMINATOR: u8 = 16;

/// The largest length, in inches, written as a fraction. A larger or non-finite one is written as a
/// decimal, as it is today.
const MAX_INCHES: f64 = 1e9;

/// How a drawing writes the length of its dimensions.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, solidcraft_derive::SerializeJson, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum LengthFormat {
    /// A decimal number with the dimension's own number of decimals.
    #[default]
    Decimal,
    /// Inches as a whole number and a reduced fraction, rounded to the nearest 1/`denominator`
    /// (one of [`DENOMINATORS`]). The dimension's own number of decimals is not used.
    FractionalInch { denominator: u8 },
}

impl LengthFormat {
    /// Whether this is the default, which a drawing does not save.
    pub fn is_default(&self) -> bool {
        *self == LengthFormat::Decimal
    }

    /// `Err` with the reason when the denominator is not one of [`DENOMINATORS`].
    pub fn validate(&self) -> Result<(), String> {
        match self {
            LengthFormat::FractionalInch { denominator } if !DENOMINATORS.contains(denominator) => {
                Err("a fractional dimension rounds to 1/2, 1/4, 1/8, 1/16, 1/32 or 1/64".into())
            }
            _ => Ok(()),
        }
    }
}

/// `inches` as a whole number and a reduced fraction, rounded to the nearest 1/`denominator`:
/// `1 3/8`, `3/8`, `2`, `-1/2`. A tie rounds away from zero (`1/32` is `1/16` at sixteenths). A
/// length that rounds to nothing is `0`, never `-0`. `None` for a denominator that is not one of
/// [`DENOMINATORS`] and for a length that is not finite or is beyond [`MAX_INCHES`], so a caller can
/// keep the decimal.
pub fn fractional_inches(inches: f64, denominator: u8) -> Option<String> {
    let units = fraction_units(inches, denominator)?;
    let denominator = u64::from(denominator);
    let (whole, part) = (units / denominator, units % denominator);
    let sign = if units > 0 && inches < 0.0 { "-" } else { "" };
    if part == 0 {
        return Some(format!("{sign}{whole}"));
    }
    let common = gcd(part, denominator);
    let fraction = format!("{}/{}", part / common, denominator / common);
    Some(if whole == 0 { format!("{sign}{fraction}") } else { format!("{sign}{whole} {fraction}") })
}

/// The length [`fractional_inches`] writes for `inches`, in inches: `3.9375` for `3 15/16`, signed,
/// `0.0` for one that rounds to nothing. `None` where it writes none, so a caller keeps the decimal.
/// A tolerance check measures from this value, as the reader of the drawing does (#27833).
pub fn rounded_to_fraction(inches: f64, denominator: u8) -> Option<f64> {
    let units = fraction_units(inches, denominator)?;
    // Exact: at most 6.4e10 units, well inside an f64's integers.
    let rounded = units as f64 / f64::from(denominator);
    Some(if units > 0 && inches < 0.0 { -rounded } else { rounded })
}

/// `inches`' magnitude in whole units of 1/`denominator`, rounded to the nearest with a tie away
/// from zero; `None` for a denominator not in [`DENOMINATORS`] and a length not finite or beyond
/// [`MAX_INCHES`]. The one rounding [`fractional_inches`] and [`rounded_to_fraction`] share.
fn fraction_units(inches: f64, denominator: u8) -> Option<u64> {
    if !DENOMINATORS.contains(&denominator) || !inches.is_finite() || inches.abs() > MAX_INCHES {
        return None;
    }
    // At most 1e9 * 64 = 6.4e10 units of 1/denominator: exact in an f64 and in a u64.
    Some((inches.abs() * f64::from(denominator)).round() as u64)
}

fn gcd(a: u64, b: u64) -> u64 {
    if b == 0 { a } else { gcd(b, a % b) }
}

#[cfg(test)]
mod tests {
    use super::{DENOMINATORS, LengthFormat, fractional_inches, rounded_to_fraction};

    #[test]
    fn lengths_read_as_whole_numbers_and_reduced_fractions() {
        for (inches, denominator, expected) in [
            (1.375, 16, "1 3/8"),
            (0.375, 16, "3/8"),
            (2.0, 16, "2"),
            (0.5, 2, "1/2"),
            (0.5, 64, "1/2"),
            (12.0 + 1.0 / 64.0, 64, "12 1/64"),
            (0.0, 16, "0"),
            (25.4 / 25.4, 8, "1"),
            (12.7 / 25.4, 16, "1/2"),
        ] {
            assert_eq!(fractional_inches(inches, denominator).as_deref(), Some(expected), "{inches} in to 1/{denominator}");
        }
    }

    #[test]
    fn a_length_rounds_to_the_nearest_fraction_and_a_tie_goes_away_from_zero() {
        for (inches, denominator, expected) in [
            (0.30, 16, "5/16"),
            (0.45, 8, "1/2"),
            (1.0 / 32.0, 16, "1/16"),
            (3.0 / 32.0, 16, "1/8"),
            (-1.0 / 32.0, 16, "-1/16"),
            (0.99, 16, "1"),
            (1.99, 4, "2"),
            (10.0 / 25.4, 64, "25/64"),
        ] {
            assert_eq!(fractional_inches(inches, denominator).as_deref(), Some(expected), "{inches} in to 1/{denominator}");
        }
    }

    #[test]
    fn a_negative_length_keeps_its_sign_and_nothing_reads_as_minus_zero() {
        assert_eq!(fractional_inches(-1.375, 16).as_deref(), Some("-1 3/8"));
        assert_eq!(fractional_inches(-0.5, 2).as_deref(), Some("-1/2"));
        assert_eq!(fractional_inches(-0.001, 16).as_deref(), Some("0"));
        assert_eq!(fractional_inches(-0.0, 16).as_deref(), Some("0"));
    }

    #[test]
    fn what_cannot_be_a_fraction_is_left_to_the_decimal() {
        assert_eq!(fractional_inches(f64::NAN, 16), None);
        assert_eq!(fractional_inches(f64::INFINITY, 16), None);
        assert_eq!(fractional_inches(2e9, 16), None);
        for bad in [0, 1, 3, 12, 100, 128, 255] {
            assert_eq!(fractional_inches(1.5, bad), None, "1/{bad}");
        }
        assert_eq!(fractional_inches(1e9, 64).as_deref(), Some("1000000000"));
    }

    #[test]
    fn every_denominator_gives_a_reduced_fraction() {
        for denominator in DENOMINATORS {
            for numerator in 0..=u32::from(denominator) {
                let text = fractional_inches(f64::from(numerator) / f64::from(denominator), denominator).unwrap_or_default();
                let (whole, fraction) = text.split_once(' ').map_or((text.as_str(), ""), |(w, f)| (w, f));
                let (top, bottom) = fraction.split_once('/').or_else(|| whole.split_once('/')).unwrap_or(("0", "1"));
                let (top, bottom): (u32, u32) = (top.parse().unwrap_or(0), bottom.parse().unwrap_or(1));
                let value = f64::from(whole.parse::<u32>().unwrap_or(0)) + f64::from(top) / f64::from(bottom);
                assert!((value - f64::from(numerator) / f64::from(denominator)).abs() < 1e-12, "{numerator}/{denominator} read {text}");
                assert!(top == 0 || bottom % 2 == 0, "{numerator}/{denominator} read {text}: not reduced");
            }
        }
    }

    /// The value a tolerance is checked from is the fraction the drawing writes (#27833): 3.937 in
    /// is 3 15/16 = 3.9375 at sixteenths and 4 at halves, a tie goes away from zero as the text
    /// does, a length that rounds to nothing is 0, and what has no fraction has no value.
    #[test]
    fn a_fraction_reads_back_as_the_length_it_writes() {
        for (inches, denominator, expected) in
            [(3.937, 16, 3.9375), (3.937, 2, 4.0), (1.0 / 32.0, 16, 0.0625), (-1.375, 16, -1.375), (-0.001, 16, 0.0), (1.01, 16, 1.0)]
        {
            assert_eq!(rounded_to_fraction(inches, denominator), Some(expected), "{inches} in to 1/{denominator}");
        }
        for denominator in DENOMINATORS {
            for step in 0..=200 {
                let inches = -5.0 + f64::from(step) * 0.0517;
                let text = fractional_inches(inches, denominator).unwrap_or_default();
                let value = rounded_to_fraction(inches, denominator).unwrap_or(f64::NAN);
                assert_eq!(fractional_inches(value, denominator).as_deref(), Some(text.as_str()), "{inches} in to 1/{denominator}");
                assert!((value * f64::from(denominator)).fract() == 0.0, "{inches} in to 1/{denominator} is {value}");
            }
        }
        assert_eq!(rounded_to_fraction(f64::NAN, 16), None);
        assert_eq!(rounded_to_fraction(2e9, 16), None);
        assert_eq!(rounded_to_fraction(1.5, 12), None);
    }

    #[test]
    fn the_default_is_decimal_and_only_the_listed_denominators_are_valid() {
        assert!(LengthFormat::default().is_default());
        assert!(LengthFormat::Decimal.validate().is_ok());
        for denominator in DENOMINATORS {
            assert!(LengthFormat::FractionalInch { denominator }.validate().is_ok());
            assert!(!LengthFormat::FractionalInch { denominator }.is_default());
        }
        for bad in [0, 1, 3, 128] {
            assert!(LengthFormat::FractionalInch { denominator: bad }.validate().is_err());
        }
    }

    #[test]
    fn the_format_saves_as_a_tagged_value() {
        let text = serde_json::to_string(&LengthFormat::FractionalInch { denominator: 16 }).unwrap_or_default();
        assert_eq!(text, r#"{"fractional_inch":{"denominator":16}}"#);
        assert_eq!(serde_json::from_str::<LengthFormat>(r#""decimal""#).ok(), Some(LengthFormat::Decimal));
        assert!(serde_json::from_str::<LengthFormat>(r#"{"fractional_inch":{"denominator":16,"x":1}}"#).is_err());
    }
}
