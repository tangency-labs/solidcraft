//! How a drawing writes an angular dimension: as decimal degrees (the default, e.g. `2.86°`), or
//! as a diametral taper ratio (e.g. `1:50` or `1:10`), matching sketch diametral taper ratios on
//! tapered journals in engineering drawings.
//!
//! For a cone dimension (`DimensionKind::Cone`, which measures the included angle `2α`), the
//! diametral taper is `2·tan(θ / 2)`. For a two-line angle dimension (`DimensionKind::Angle`,
//! measuring the half-angle `α` between an axis and a tapered edge), the diametral taper is
//! `2·tan(θ)`. Taper ratios `≤ 1` format as `1:<run>` (e.g. `1:50`, `1:10`, `1:1`), and steeper
//! ratios `> 1` format as `<change>:1` (e.g. `2:1`). Zero, right/straight, obtuse, non-finite, or
//! extreme angles (past [`MAX_TAPER`]) fall back to decimal degrees.

use std::f64::consts::FRAC_PI_2;

use cad_geom::det::DetMath;
use serde::{Deserialize, Serialize};

use crate::display_units::{MAX_DECIMALS, NumberFormat, format_number};

/// The largest taper ratio number written as a ratio. Larger ratios (extremely shallow or nearly
/// vertical tapers) fall back to decimal degrees.
const MAX_TAPER: f64 = 1e9;

/// Tolerance below 90° where `tan(α)` diverges toward infinity.
const RIGHT_ANGLE_EPS: f64 = 1e-12;

/// How a drawing or angular dimension writes its angle.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum AngleFormat {
    /// Decimal degrees with the degree sign (`2.86°`).
    #[default]
    Decimal,
    /// Diametral taper ratio (`1:50`, `1:10`, `2:1`).
    Taper,
}

impl AngleFormat {
    /// Whether this is the default, which a drawing does not save.
    pub fn is_default(&self) -> bool {
        *self == AngleFormat::Decimal
    }
}

/// Format an angle in radians as a diametral taper ratio (`1:50`, `1:10`, `1:19.08`, `2:1`).
///
/// When `is_included` is true (a cone's included angle `2α`), the half-angle is `radians / 2`;
/// otherwise `radians` is taken as the half-angle `α` (matching a sketch diametral taper between
/// two lines). Trailing fractional zeros are suppressed so exact tapers such as `1:50` do not
/// print as `1:50.00` under default precision, while non-integer tapers keep up to `decimals`
/// places (respecting `number.marker`). Returns `None` for zero, right/straight, obtuse,
/// non-finite, or extreme angles so the caller can fall back to decimal degrees.
pub fn format_taper(radians: f64, is_included: bool, decimals: u8, number: &NumberFormat) -> Option<String> {
    taper_parts(radians, is_included, decimals, number).map(|(text, _)| text)
}

/// The angle in radians represented by the diametral taper ratio [`format_taper`] prints.
///
/// Used when checking whether rounding a displayed taper puts the unrounded measurement outside
/// its tolerance, mirroring [`super::length_format::rounded_to_fraction`]. Returns `None` when
/// [`format_taper`] falls back to decimal degrees.
pub fn rounded_to_taper(radians: f64, is_included: bool, decimals: u8, number: &NumberFormat) -> Option<f64> {
    taper_parts(radians, is_included, decimals, number).map(|(_, shown_radians)| shown_radians)
}

/// Shared taper formatting and back-conversion so [`format_taper`] and [`rounded_to_taper`] always
/// agree on the exact rounded ratio.
fn taper_parts(radians: f64, is_included: bool, decimals: u8, number: &NumberFormat) -> Option<(String, f64)> {
    if !radians.is_finite() {
        return None;
    }
    let half_angle = if is_included { radians * 0.5 } else { radians };
    if !half_angle.is_finite() || half_angle <= 0.0 || half_angle >= FRAC_PI_2 - RIGHT_ANGLE_EPS {
        return None;
    }
    let taper = 2.0 * half_angle.det_tan();
    if !taper.is_finite() || taper <= 0.0 {
        return None;
    }
    let places = decimals.min(MAX_DECIMALS);
    let compact = NumberFormat { trailing_zeros: false, ..*number };
    if taper <= 1.0 + 1e-12 {
        let run = 1.0 / taper;
        if !run.is_finite() || run > MAX_TAPER {
            return None;
        }
        let shown = format_number(run, places, &compact).ok()?;
        if !shown.value.is_finite() || shown.value <= 0.0 {
            return None;
        }
        let half = 0.5_f64.det_atan2(shown.value);
        let shown_rad = if is_included { 2.0 * half } else { half };
        Some((format!("1:{}", shown.text), shown_rad))
    } else {
        if taper > MAX_TAPER {
            return None;
        }
        let shown = format_number(taper, places, &compact).ok()?;
        if !shown.value.is_finite() || shown.value <= 0.0 {
            return None;
        }
        let half = (shown.value * 0.5).det_atan2(1.0);
        let shown_rad = if is_included { 2.0 * half } else { half };
        Some((format!("{}:1", shown.text), shown_rad))
    }
}

#[cfg(test)]
mod tests {
    use cad_geom::det::DetMath;

    use super::{AngleFormat, format_taper, rounded_to_taper};
    use crate::display_units::{DecimalMarker, NumberFormat};

    #[test]
    fn standard_diametral_tapers_match_half_angle_and_included_cone_angle() {
        let f = NumberFormat::default();
        for (change, run, decimals, expected) in [
            (1.0, 50.0, 2, "1:50"),
            (1.0, 10.0, 2, "1:10"),
            (1.0, 20.0, 2, "1:20"),
            (1.0, 1.0, 2, "1:1"),
            (1.0, 12.5, 2, "1:12.5"),
            (1.0, 50.0, 0, "1:50"),
            (2.0, 1.0, 2, "2:1"),
            (3.0, 1.0, 2, "3:1"),
        ] {
            let half_angle = (change * 0.5).det_atan2(run);
            let included = 2.0 * half_angle;
            assert_eq!(format_taper(half_angle, false, decimals, &f).as_deref(), Some(expected), "half-angle {change}:{run}");
            assert_eq!(format_taper(included, true, decimals, &f).as_deref(), Some(expected), "cone {change}:{run}");
            assert!((rounded_to_taper(half_angle, false, decimals, &f).unwrap() - half_angle).abs() < 1e-12);
            assert!((rounded_to_taper(included, true, decimals, &f).unwrap() - included).abs() < 1e-12);
        }
    }

    #[test]
    fn non_integer_tapers_respect_decimals_and_decimal_marker() {
        let point = NumberFormat::default();
        let comma = NumberFormat { marker: DecimalMarker::Comma, ..point };
        // Half-angle 1.5° -> taper = 2 * tan(1.5°) ≈ 0.0523717 -> 1 / taper ≈ 19.09427
        let angle = 1.5_f64.to_radians();
        assert_eq!(format_taper(angle, false, 0, &point).as_deref(), Some("1:19"));
        assert_eq!(format_taper(angle, false, 1, &point).as_deref(), Some("1:19.1"));
        assert_eq!(format_taper(angle, false, 2, &point).as_deref(), Some("1:19.09"));
        assert_eq!(format_taper(angle, false, 2, &comma).as_deref(), Some("1:19,09"));
    }

    #[test]
    fn zero_right_obtuse_and_non_finite_angles_fall_back() {
        let f = NumberFormat::default();
        for bad in [0.0, -0.1, std::f64::consts::FRAC_PI_2, 120.0_f64.to_radians(), std::f64::consts::PI, f64::NAN, f64::INFINITY, 1e-12] {
            assert_eq!(format_taper(bad, false, 2, &f), None, "half-angle {bad}");
        }
        // Included cone angle of 90° (half-angle 45°, taper 2:1) is valid, while 180° falls back.
        assert_eq!(format_taper(std::f64::consts::FRAC_PI_2, true, 2, &f).as_deref(), Some("2:1"));
        assert_eq!(format_taper(std::f64::consts::PI, true, 2, &f), None);
    }

    #[test]
    fn angle_format_serializes_as_snake_case() {
        assert!(AngleFormat::default().is_default());
        assert!(!AngleFormat::Taper.is_default());
        assert_eq!(serde_json::to_string(&AngleFormat::Decimal).unwrap_or_default(), r#""decimal""#);
        assert_eq!(serde_json::to_string(&AngleFormat::Taper).unwrap_or_default(), r#""taper""#);
        assert_eq!(serde_json::from_str::<AngleFormat>(r#""taper""#).ok(), Some(AngleFormat::Taper));
        assert!(serde_json::from_str::<AngleFormat>(r#""bogus""#).is_err());
    }
}
